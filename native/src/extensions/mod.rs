//! Extensions: one `.js` file each, the same files as in the Tauri client (`docs/extensions.md`). Every call of an
//! extension comes here and is checked against its manifest and what the user approved. Nothing here trusts what it sends.

mod engine;
pub mod net;
pub mod store;

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::{Path, PathBuf};

use engine::{Engine, Event, What};
use futures::channel::mpsc::{unbounded, UnboundedReceiver, UnboundedSender};
use iced::widget::{operation, text_editor};
use iced::{clipboard, Task};
use net::{Problem, Request, Response};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use store::Found;

use crate::view::t;
use crate::{commands, servers, App, Message};

pub const MAX_SOURCE: usize = 512 * 1024;
const MAX_TEXT: usize = 1024 * 1024;
/// One line in a chat.
const MAX_SEND: usize = 400;
const FILE: &str = "extensions.json";
const SCRIPT: &str = "main.js";
/// The first field of a dialog.
pub const FIELD_ID: &str = "extension-field";

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Manifest {
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub description: String,
    api: u32,
    #[serde(default)]
    pub permissions: Permissions,
    #[serde(default)]
    pub settings: Vec<Setting>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct Permissions {
    #[serde(default)]
    pub network: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Setting {
    pub key: String,
    #[serde(default)]
    pub label: String,
    #[serde(rename = "type")]
    pub kind: Kind,
    #[serde(default)]
    default: Value,
    #[serde(default)]
    pub placeholder: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Text,
    Boolean,
}

/// Reads and checks the first comment of an extension.
pub fn read_manifest(source: &str) -> Result<Manifest, String> {
    let comment = source.trim_start_matches('\u{feff}').trim_start().strip_prefix("/*").and_then(|rest| rest.split_once("*/"));
    let json = comment.and_then(|(comment, _)| comment.trim().strip_prefix("luna-extension"));
    let json = json.ok_or("The file must start with a /* luna-extension { ... } */ comment")?;
    let manifest: Manifest = serde_json::from_str(json.trim()).map_err(|error| format!("Invalid manifest: {error}"))?;

    let id = &manifest.id;
    if !(2..=40).contains(&id.len())
        || id.starts_with('-')
        || !id.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
    {
        return Err("Manifest id must be 2-40 characters: lowercase letters, digits and dashes".into());
    }
    if manifest.name.trim().is_empty() || manifest.name.len() > 60 || manifest.version.trim().is_empty() || manifest.version.len() > 24 {
        return Err("Manifest name must be 1-60 characters and version 1-24".into());
    }
    if manifest.api != 1 {
        return Err(format!("This Luna supports extension API 1, the extension needs {}", manifest.api));
    }
    let is_host = |entry: &String| {
        let (host, port) = entry.split_once(':').map_or((entry.as_str(), None), |(host, port)| (host, Some(port)));
        let is_name =
            !host.is_empty() && host.len() <= 253 && host.bytes().all(|byte| byte.is_ascii_alphanumeric() || b".-".contains(&byte));
        is_name && port.is_none_or(|port| port.parse::<u16>().is_ok())
    };
    if manifest.permissions.network.len() > 10 || !manifest.permissions.network.iter().all(is_host) {
        return Err("permissions.network must list at most 10 plain `host` or `host:port` entries".into());
    }
    let is_key = |key: &str| (1..=32).contains(&key.len()) && key.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'_');
    if manifest.settings.len() > 20 || !manifest.settings.iter().all(|setting| is_key(&setting.key)) {
        return Err("An extension can have at most 20 settings, with keys of letters, digits and _".into());
    }
    Ok(manifest)
}

/// What the user decided about an extension.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct State {
    enabled: bool,
    /// The servers it may reach.
    network: Vec<String>,
    settings: Map<String, Value>,
    /// The certificates the user trusted, by host.
    pins: BTreeMap<String, String>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    states: BTreeMap<String, State>,
    /// The folder or address of the store.
    store: String,
    store_pin: Option<String>,
}

/// Where a command was run.
#[derive(Debug, Clone, PartialEq)]
pub struct Chat {
    pub server: String,
    pub target: String,
}

pub struct Field {
    name: String,
    pub label: String,
    pub placeholder: String,
    required: bool,
    pub value: Text,
}

pub enum Text {
    Line(String),
    Lines(text_editor::Content),
}

impl Field {
    fn text(&self) -> String {
        match &self.value {
            Text::Line(text) => text.clone(),
            Text::Lines(content) => content.text(),
        }
    }
}

pub struct Button {
    pub id: String,
    pub label: String,
    pub primary: bool,
}

/// A window an extension asked for, or our own question about one.
pub struct Dialog {
    /// The name of the extension; always shown.
    pub from: String,
    pub title: String,
    pub text: String,
    pub fields: Vec<Field>,
    pub link: String,
    pub copy: String,
    pub send: String,
    pub buttons: Vec<Button>,
    /// Where `send` goes.
    pub chat: Option<Chat>,
    pub copied: bool,
    /// Whether it was sent, once that was tried.
    pub sent: Option<bool>,
    then: Then,
}

enum Then {
    Answer(Call),
    Install(Box<Found>),
    Trust { call: Call, request: Request, host: String, pin: String },
    TrustStore(String),
}

/// Says who waits for an answer.
#[derive(Debug, Clone)]
pub struct Call {
    id: String,
    start: u64,
    call: u64,
}

fn cut(value: &Value, max: usize) -> String {
    value.as_str().map(|text| text.chars().take(max).collect()).unwrap_or_default()
}

impl Dialog {
    /// Takes what an extension sent, as `cleanDialog` does.
    fn read(from: &str, input: &Value, chat: Option<Chat>, then: Then) -> Result<Self, String> {
        let list = |name: &str, max: usize| input[name].as_array().map(Vec::as_slice).unwrap_or_default().iter().take(max);
        let mut fields = Vec::new();
        for field in list("fields", 5) {
            let name = cut(&field["name"], 32);
            let is_name = !name.is_empty()
                && !name.starts_with(|c: char| c.is_ascii_digit())
                && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
            if !is_name {
                return Err("Invalid dialog field name".into());
            }
            let value = cut(&field["value"], MAX_TEXT);
            let value = if field["type"] == "textarea" { Text::Lines(text_editor::Content::with_text(&value)) } else { Text::Line(value) };
            fields.push(Field {
                name,
                label: cut(&field["label"], 80),
                placeholder: cut(&field["placeholder"], 120),
                required: field["required"] == true,
                value,
            });
        }
        let or = |text: String, other: &str| if text.is_empty() { other.to_string() } else { text };
        let buttons = list("buttons", 4).map(|button| Button {
            id: or(cut(&button["id"], 20), "ok"),
            label: or(cut(&button["label"], 30), "OK"),
            primary: button["primary"] == true,
        });
        let mut buttons: Vec<Button> = buttons.collect();
        if buttons.is_empty() {
            buttons.push(Button { id: "ok".into(), label: "OK".into(), primary: true });
        }
        let send = input["sendText"].as_str().unwrap_or_default().to_string();
        if send.chars().count() > MAX_SEND || send.contains(['\r', '\n', '\0']) {
            return Err(format!("sendText must be a single line of at most {MAX_SEND} characters"));
        }
        let link = cut(&input["link"], 500);
        let is_web = ["http://", "https://"].iter().any(|start| link.to_ascii_lowercase().starts_with(start));
        Ok(Self {
            from: from.into(),
            title: or(cut(&input["title"], 100), "Extension"),
            text: cut(&input["text"], 4000),
            fields,
            link: if is_web { link } else { String::new() },
            copy: cut(&input["copyText"], MAX_TEXT),
            chat: chat.filter(|_| !send.is_empty()),
            send,
            buttons,
            copied: false,
            sent: None,
            then,
        })
    }

    /// Our own question, which is either confirmed or not.
    fn ask(from: &str, title: String, text: String, confirm: &str, then: Then) -> Self {
        let button = |id: &str, label: &str, primary| Button { id: id.into(), label: label.into(), primary };
        Self {
            from: from.into(),
            title,
            text,
            fields: Vec::new(),
            link: String::new(),
            copy: String::new(),
            send: String::new(),
            buttons: vec![button("cancel", t("Cancel", "Anuluj"), false), button("yes", confirm, true)],
            chat: None,
            copied: false,
            sent: None,
            then,
        }
    }

    pub fn is_complete(&self) -> bool {
        self.fields.iter().all(|field| !field.required || !field.text().trim().is_empty())
    }

    /// What the copy button copies.
    pub fn copied_text(&self) -> &str {
        if self.copy.is_empty() {
            &self.link
        } else {
            &self.copy
        }
    }
}

#[derive(Debug, Clone)]
pub enum Do {
    Event(Box<Event>),
    Responded(Box<(Call, Request, Result<Response, Problem>)>),
    Enable(String, bool),
    Set(String, String, Box<Value>),
    /// Forgets a trusted certificate: the extension and the host.
    Forget(String, String),
    AskRemove(Option<String>),
    Remove(String),
    Add,
    Chosen(Option<PathBuf>),
    Place(String),
    ChooseFolder,
    Browse,
    Browsed(String, Result<Vec<Found>, Problem>),
    ForgetStore,
    /// Asks about the extension of the store with this id.
    Install(String),
    Type(usize, String),
    Edit(usize, text_editor::Action),
    Press(String),
    Copy,
    Send,
}

pub struct Extensions {
    dir: PathBuf,
    pub installed: Vec<Manifest>,
    saved: Saved,
    engines: HashMap<String, Engine>,
    starts: u64,
    /// The commands of running extensions: name -> (extension, description).
    commands: BTreeMap<String, (String, String)>,
    chats: HashMap<String, Chat>,
    /// The first one is shown.
    pub dialogs: VecDeque<Dialog>,
    /// The last problem of an extension.
    pub problems: HashMap<String, String>,
    pub removing: Option<String>,
    /// Whether the last change went wrong.
    pub error: Option<String>,
    pub loading: bool,
    /// What the store has, once it was opened.
    pub found: Option<Vec<Found>>,
    pub store_error: Option<String>,
    sender: UnboundedSender<Event>,
    receiver: Option<UnboundedReceiver<Event>>,
}

impl Extensions {
    /// Reads what is installed, without starting it.
    pub fn load(dir: &Path) -> Self {
        let (sender, receiver) = unbounded();
        let json = std::fs::read_to_string(dir.join(FILE)).unwrap_or_default();
        let mut extensions = Self {
            dir: dir.into(),
            installed: Vec::new(),
            saved: serde_json::from_str(&json).unwrap_or_default(),
            engines: HashMap::new(),
            starts: 0,
            commands: BTreeMap::new(),
            chats: HashMap::new(),
            dialogs: VecDeque::new(),
            problems: HashMap::new(),
            removing: None,
            error: None,
            loading: false,
            found: None,
            store_error: None,
            sender,
            receiver: Some(receiver),
        };
        extensions.list();
        extensions
    }

    fn folder(&self, id: &str) -> PathBuf {
        self.dir.join("extensions").join(id)
    }

    fn list(&mut self) {
        let folders = std::fs::read_dir(self.dir.join("extensions")).into_iter().flatten().flatten();
        let manifests = folders.filter_map(|folder| {
            let manifest = read_manifest(&std::fs::read_to_string(folder.path().join(SCRIPT)).ok()?).ok()?;
            (folder.file_name().to_str() == Some(manifest.id.as_str())).then_some(manifest)
        });
        self.installed = manifests.collect();
        self.installed.sort_by_key(|manifest| manifest.name.to_lowercase());
    }

    /// Starts what is turned on. The answers arrive through the task.
    pub fn start_all(&mut self) -> Task<Message> {
        let ids: Vec<String> = self.installed.iter().map(|manifest| manifest.id.clone()).collect();
        ids.iter().for_each(|id| self.start(id));
        self.receiver.take().map_or_else(Task::none, |receiver| Task::run(receiver, |event| Message::Extension(Do::Event(event.into()))))
    }

    fn start(&mut self, id: &str) {
        if self.engines.contains_key(id) || !self.is_enabled(id) {
            return;
        }
        self.problems.remove(id);
        match std::fs::read_to_string(self.folder(id).join(SCRIPT)) {
            Ok(source) => {
                self.starts += 1;
                self.engines.insert(id.into(), Engine::new(id, self.starts, source, self.sender.clone()));
            }
            Err(error) => drop(self.problems.insert(id.into(), error.to_string())),
        }
    }

    fn stop(&mut self, id: &str) {
        self.engines.remove(id);
        self.commands.retain(|_, (owner, _)| owner != id);
        self.chats.remove(id);
        self.dialogs.retain(|dialog| !matches!(&dialog.then, Then::Answer(call) | Then::Trust { call, .. } if call.id == id));
    }

    pub fn is_enabled(&self, id: &str) -> bool {
        self.saved.states.get(id).is_some_and(|state| state.enabled)
    }

    pub fn store(&self) -> &str {
        &self.saved.store
    }

    pub fn trusts_store(&self) -> bool {
        self.saved.store_pin.is_some()
    }

    pub fn trusted(&self, id: &str) -> impl Iterator<Item = &String> {
        self.saved.states.get(id).into_iter().flat_map(|state| state.pins.keys())
    }

    fn manifest(&self, id: &str) -> Option<&Manifest> {
        self.installed.iter().find(|manifest| manifest.id == id)
    }

    /// The value the user gave, or the one the extension suggests.
    pub fn value(&self, id: &str, setting: &Setting) -> Value {
        let fits = |value: &&Value| if setting.kind == Kind::Text { value.is_string() } else { value.is_boolean() };
        let own = self.saved.states.get(id).and_then(|state| state.settings.get(&setting.key));
        let nothing = if setting.kind == Kind::Text { json!("") } else { json!(false) };
        own.filter(fits).or(Some(&setting.default).filter(fits)).cloned().unwrap_or(nothing)
    }

    fn save(&mut self) {
        let json = serde_json::to_vec_pretty(&self.saved).unwrap_or_default();
        self.error = servers::write(&self.dir, FILE, &json)
            .err()
            .map(|error| format!("{}: {error}", t("Settings not saved", "Nie zapisano ustawień")));
    }

    fn install(&mut self, found: Found) -> Result<(), String> {
        let Found { manifest, source } = found;
        self.stop(&manifest.id);
        servers::write(&self.folder(&manifest.id), SCRIPT, source.as_bytes()).map_err(|error| error.to_string())?;
        let state = self.saved.states.entry(manifest.id.clone()).or_default();
        state.enabled = true;
        state.network = manifest.permissions.network.clone();
        self.save();
        self.list();
        self.start(&manifest.id);
        Ok(())
    }

    fn remove(&mut self, id: &str) -> Result<(), String> {
        if self.manifest(id).is_none() {
            return Ok(());
        }
        self.stop(id);
        // Only what we put there; the folder goes when nothing else is in it.
        std::fs::remove_file(self.folder(id).join(SCRIPT)).map_err(|error| error.to_string())?;
        let _ = std::fs::remove_dir(self.folder(id));
        self.saved.states.remove(id);
        self.problems.remove(id);
        self.save();
        self.list();
        Ok(())
    }

    /// Whether a command belongs to an extension, which then runs it.
    pub fn run(&mut self, name: &str, args: &str, chat: Option<Chat>) -> bool {
        let Some((id, _)) = self.commands.get(name) else { return false };
        if let Some(engine) = self.engines.get(id) {
            engine.command(name, args);
            match chat {
                Some(chat) => self.chats.insert(id.clone(), chat),
                None => self.chats.remove(id),
            };
        }
        true
    }

    /// The commands whose name has this in it, with their descriptions.
    pub fn commands(&self) -> impl Iterator<Item = (&str, &str)> {
        self.commands.iter().map(|(name, (_, about))| (name.as_str(), about.as_str()))
    }

    fn answer(&self, call: &Call, result: Result<Value, String>) {
        if let Some(engine) = self.engines.get(&call.id).filter(|engine| engine.start == call.start) {
            engine.answer(call.call, result);
        }
    }

    fn show(&mut self, dialog: Dialog) -> Task<Message> {
        self.dialogs.push_back(dialog);
        if self.dialogs.len() == 1 {
            operation::focus(FIELD_ID)
        } else {
            Task::none()
        }
    }

    fn request(&self, call: Call, request: Request) -> Task<Message> {
        let (Some(manifest), Some(state)) = (self.manifest(&call.id), self.saved.states.get(&call.id)) else { return Task::none() };
        // Only what the extension names and the user approved.
        let allowed = manifest.permissions.network.iter().filter(|host| state.network.contains(host)).cloned().collect();
        let pin = state.pins.get(&net::host(&request.url)).cloned();
        Task::perform(net::request(request.clone(), allowed, pin), move |result| {
            Message::Extension(Do::Responded((call.clone(), request.clone(), result).into()))
        })
    }

    fn call(&mut self, call: Call, method: &str, params: &Value) -> Task<Message> {
        let Some(manifest) = self.manifest(&call.id) else { return Task::none() };
        let result = match method {
            "ready" => Ok(Value::Null),
            "log" => {
                self.problems.insert(call.id.clone(), cut(&params["text"], 500));
                Ok(Value::Null)
            }
            "settings.get" => Ok(manifest
                .settings
                .iter()
                .map(|setting| (setting.key.clone(), self.value(&call.id, setting)))
                .collect::<Map<_, _>>()
                .into()),
            "commands.register" => self.register(&call.id, params).map(|()| Value::Null),
            "ui.dialog" => match Dialog::read(&manifest.name, params, self.chats.get(&call.id).cloned(), Then::Answer(call.clone())) {
                Ok(dialog) => return self.show(dialog),
                Err(error) => Err(error),
            },
            "http.request" => match Request::read(params) {
                Ok(request) => return self.request(call, request),
                Err(error) => Err(error),
            },
            _ => Err(format!("Unknown call: {method}")),
        };
        self.answer(&call, result);
        Task::none()
    }

    fn register(&mut self, id: &str, params: &Value) -> Result<(), String> {
        let name = cut(&params["name"], 21).to_lowercase();
        let is_name = (1..=20).contains(&name.len())
            && name.starts_with(|c: char| c.is_ascii_lowercase())
            && name.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || b"-_".contains(&byte));
        if !is_name {
            return Err("Command names are lowercase letters, digits, - and _ (up to 20)".into());
        }
        if commands::is_taken(&name) || self.commands.get(&name).is_some_and(|(owner, _)| owner != id) {
            return Err(format!("/{name} already exists"));
        }
        let about = cut(&params["description"], 120);
        let about = if about.is_empty() { self.manifest(id).map(|manifest| manifest.name.clone()).unwrap_or_default() } else { about };
        self.commands.insert(name, (id.into(), about));
        Ok(())
    }

    fn ask_install(&mut self, found: Found) -> Task<Message> {
        let Manifest { name, version, author, description, .. } = found.manifest.clone();
        let author = if author.is_empty() { String::new() } else { format!(" · {author}") };
        let network = network(&found.manifest);
        let dialog = Dialog::ask(
            &name,
            t("Install the extension “{}”?", "Zainstalować rozszerzenie „{}”?").replace("{}", &name),
            format!("{} {version}{author}\n{description}\n\n{}: {network}.", t("Version", "Wersja"), t("Permissions", "Uprawnienia")),
            t("Install", "Zainstaluj"),
            Then::Install(Box::new(found)),
        );
        self.show(dialog)
    }

    fn browse(&mut self) -> Task<Message> {
        let place = self.saved.store.trim().to_string();
        if place.is_empty() {
            return Task::none();
        }
        self.loading = true;
        self.store_error = None;
        Task::perform(store::browse(place.clone(), self.saved.store_pin.clone()), move |found| {
            Message::Extension(Do::Browsed(place.clone(), found))
        })
    }

    /// Closes the shown dialog with one of its buttons.
    fn finish(&mut self, button: &str) -> Task<Message> {
        let Some(dialog) = self.dialogs.pop_front() else { return Task::none() };
        let is_yes = button == "yes";
        let next = if self.dialogs.is_empty() { Task::none() } else { operation::focus(FIELD_ID) };
        let task = match dialog.then {
            Then::Answer(call) => {
                let values: Map<String, Value> = dialog.fields.iter().map(|field| (field.name.clone(), field.text().into())).collect();
                self.answer(&call, Ok(json!({ "button": button, "values": values })));
                Task::none()
            }
            Then::Install(found) if is_yes => {
                if let Err(error) = self.install(*found) {
                    self.error = Some(format!("{}: {error}", t("Could not install", "Nie udało się zainstalować")));
                }
                Task::none()
            }
            Then::Trust { call, request, host, pin } if is_yes => {
                self.saved.states.entry(call.id.clone()).or_default().pins.insert(host, pin);
                self.save();
                self.request(call, request)
            }
            Then::Trust { call, host, .. } => {
                self.answer(
                    &call,
                    Err(t("The certificate of {} was not trusted.", "Nie zaufano certyfikatowi serwera {}.").replace("{}", &host)),
                );
                Task::none()
            }
            Then::TrustStore(pin) if is_yes => {
                self.saved.store_pin = Some(pin);
                self.save();
                self.browse()
            }
            Then::Install(_) | Then::TrustStore(_) => Task::none(),
        };
        Task::batch([task, next])
    }
}

/// What an extension may reach.
pub fn network(manifest: &Manifest) -> String {
    match manifest.permissions.network.as_slice() {
        [] => t("No network access", "Bez dostępu do sieci").into(),
        hosts => format!("{}: {}", t("Network", "Sieć"), hosts.join(", ")),
    }
}

fn trust(who: &str, host: &str, pin: &str) -> (String, String) {
    let text = t(
        "“{name}” connects to {host}, but the system does not trust this server's certificate (usually a company's internal certificate authority).\n\nSHA-256 fingerprint:\n{pin}\n\nOnly trust it if this fingerprint matches the one you know. Luna will remember this one certificate and reject any other.",
        "„{name}” łączy się z {host}, ale system nie ufa certyfikatowi tego serwera (zwykle to wewnętrzny urząd certyfikacji firmy).\n\nOdcisk SHA-256:\n{pin}\n\nZaufaj tylko wtedy, gdy ten odcisk zgadza się z tym, który znasz. Luna zapamięta ten jeden certyfikat i odrzuci każdy inny.",
    );
    let title = t("Trust this server's certificate?", "Zaufać certyfikatowi serwera?");
    (title.into(), text.replace("{host}", host).replace("{pin}", pin).replace("{name}", who))
}

fn changed(host: &str) -> String {
    t("The certificate of {} differs from the one you trusted. If the change is expected, choose “Forget” for it in Luna features → Extensions.", "Certyfikat serwera {} jest inny niż ten, któremu zaufano. Jeśli to zmiana planowana, wybierz przy nim „Zapomnij” w Funkcje Luna → Rozszerzenia.").replace("{}", host)
}

impl App {
    /// Closes the window of an extension like its X. False when there is none.
    pub fn dismiss_extension(&mut self) -> bool {
        let is_open = !self.extensions.dialogs.is_empty();
        if is_open {
            drop(self.extensions.finish("dismiss"));
        }
        is_open
    }

    pub fn extension(&mut self, message: Do) -> Task<Message> {
        let extensions = &mut self.extensions;
        match message {
            Do::Event(event) => {
                let Event { id, start, what } = *event;
                // One that was stopped has nothing more to say.
                if extensions.engines.get(&id).is_none_or(|engine| engine.start != start) {
                    return Task::none();
                }
                match what {
                    What::Call { call, method, params } => return extensions.call(Call { id, start, call }, &method, &params),
                    What::Failed(error) => {
                        extensions.stop(&id);
                        extensions.problems.insert(id, error);
                    }
                }
            }
            Do::Responded(answer) => {
                let (call, request, result) = *answer;
                let host = net::host(&request.url);
                match result {
                    Ok(response) => extensions.answer(&call, Ok(response.json())),
                    Err(Problem::Other(error)) => extensions.answer(&call, Err(error)),
                    Err(Problem::Changed) => extensions.answer(&call, Err(changed(&host))),
                    Err(Problem::Untrusted(pin)) => {
                        // It may have been stopped in the meantime.
                        if extensions.engines.get(&call.id).is_none_or(|engine| engine.start != call.start) {
                            return Task::none();
                        }
                        let Some(name) = extensions.manifest(&call.id).map(|manifest| manifest.name.clone()) else { return Task::none() };
                        let (title, text) = trust(&name, &host, &pin);
                        return extensions.show(Dialog::ask(
                            &name,
                            title,
                            text,
                            t("Trust", "Zaufaj"),
                            Then::Trust { call, request, host, pin },
                        ));
                    }
                }
            }
            Do::Enable(id, enabled) => {
                extensions.saved.states.entry(id.clone()).or_default().enabled = enabled;
                extensions.save();
                if enabled {
                    extensions.start(&id)
                } else {
                    extensions.stop(&id)
                }
            }
            Do::Set(id, key, value) => {
                extensions.saved.states.entry(id).or_default().settings.insert(key, *value);
                extensions.save();
            }
            Do::Forget(id, host) => {
                if let Some(state) = extensions.saved.states.get_mut(&id) {
                    state.pins.remove(&host);
                }
                extensions.save();
            }
            Do::AskRemove(id) => extensions.removing = id,
            Do::Remove(id) => {
                extensions.removing = None;
                if let Err(error) = extensions.remove(&id) {
                    extensions.error = Some(error);
                }
            }
            Do::Add => return Task::perform(crate::choose_file("JavaScript", &["js"]), |path| Message::Extension(Do::Chosen(path))),
            Do::Chosen(None) => {}
            Do::Chosen(Some(path)) => {
                let read = || {
                    if std::fs::metadata(&path).map_err(|error| error.to_string())?.len() > MAX_SOURCE as u64 {
                        return Err(t("The file is larger than 512 KB", "Plik jest większy niż 512 KB").to_string());
                    }
                    let source = std::fs::read_to_string(&path).map_err(|error| error.to_string())?;
                    Ok(Found { manifest: read_manifest(&source)?, source })
                };
                match read() {
                    Ok(found) => return extensions.ask_install(found),
                    Err(error) => extensions.error = Some(format!("{}: {error}", t("Could not install", "Nie udało się zainstalować"))),
                }
            }
            Do::Place(place) => {
                // A certificate belongs to the server it came from.
                if net::host(&place) != net::host(&extensions.saved.store) {
                    extensions.saved.store_pin = None;
                }
                extensions.saved.store = place;
                extensions.found = None;
                extensions.store_error = None;
                extensions.save();
            }
            Do::ChooseFolder => {
                let folder = async { rfd::AsyncFileDialog::new().pick_folder().await.map(|folder| folder.path().display().to_string()) };
                return Task::perform(folder, |folder| folder).and_then(|folder| {
                    Task::done(Message::Extension(Do::Place(folder))).chain(Task::done(Message::Extension(Do::Browse)))
                });
            }
            Do::Browse => return extensions.browse(),
            Do::Browsed(place, result) => {
                // Another store was chosen in the meantime.
                if place != extensions.saved.store.trim() {
                    return Task::none();
                }
                extensions.loading = false;
                match result {
                    Ok(found) => extensions.found = Some(found),
                    Err(Problem::Other(error)) => extensions.store_error = Some(error),
                    Err(Problem::Changed) => extensions.store_error = Some(changed(&net::host(&place))),
                    Err(Problem::Untrusted(pin)) => {
                        let name = t("Extension store", "Sklep z rozszerzeniami");
                        let (title, text) = trust(name, &net::host(&place), &pin);
                        return extensions.show(Dialog::ask(name, title, text, t("Trust", "Zaufaj"), Then::TrustStore(pin)));
                    }
                }
            }
            Do::ForgetStore => {
                extensions.saved.store_pin = None;
                extensions.store_error = None;
                extensions.save();
            }
            Do::Install(id) => {
                let found = extensions.found.iter().flatten().find(|found| found.manifest.id == id).cloned();
                return found.map_or_else(Task::none, |found| extensions.ask_install(found));
            }
            Do::Type(index, text) => {
                if let Some(Field { value: Text::Line(value), .. }) =
                    extensions.dialogs.front_mut().and_then(|dialog| dialog.fields.get_mut(index))
                {
                    *value = text;
                }
            }
            Do::Edit(index, action) => {
                if let Some(Field { value: Text::Lines(content), .. }) =
                    extensions.dialogs.front_mut().and_then(|dialog| dialog.fields.get_mut(index))
                {
                    content.perform(action);
                }
            }
            Do::Press(button) => return extensions.finish(&button),
            Do::Copy => {
                if let Some(dialog) = extensions.dialogs.front_mut() {
                    dialog.copied = true;
                    return clipboard::write(dialog.copied_text().to_string());
                }
            }
            Do::Send => {
                let Some((chat, text)) = extensions
                    .dialogs
                    .front()
                    .filter(|dialog| dialog.sent != Some(true))
                    .and_then(|dialog| Some((dialog.chat.clone()?, dialog.send.clone())))
                else {
                    return Task::none();
                };
                let sent = self.say(&chat, &text);
                if let Some(dialog) = self.extensions.dialogs.front_mut() {
                    dialog.sent = Some(sent);
                }
            }
        }
        Task::none()
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    const HEAD: &str = r#"/* luna-extension {"id":"demo","name":"Demo","version":"1.0.0","api":1,"settings":[{"key":"who","type":"text","default":"x"}]} */"#;

    fn started(name: &str, source: &str) -> (Extensions, UnboundedReceiver<Event>, PathBuf) {
        let dir = std::env::temp_dir().join(format!("luna-ext-{name}-{}", servers::new_id()));
        let mut extensions = Extensions::load(&dir);
        extensions.install(Found { manifest: read_manifest(source).unwrap(), source: source.into() }).unwrap();
        let receiver = extensions.receiver.take().unwrap();
        (extensions, receiver, dir)
    }

    /// Takes calls until `is_done`, or fails after ten seconds.
    fn serve(extensions: &mut Extensions, receiver: &mut UnboundedReceiver<Event>, is_done: impl Fn(&Extensions) -> bool) {
        let since = Instant::now();
        while !is_done(extensions) {
            assert!(since.elapsed() < Duration::from_secs(10), "nothing happened: {:?}", extensions.problems);
            match receiver.try_recv() {
                Ok(Event { id, start, what: What::Call { call, method, params } }) => {
                    drop(extensions.call(Call { id, start, call }, &method, &params))
                }
                Ok(Event { id, what: What::Failed(error), .. }) => drop(extensions.problems.insert(id, error)),
                Err(_) => std::thread::sleep(Duration::from_millis(5)),
            }
        }
    }

    #[test]
    fn the_example_of_the_docs_works() {
        let source = include_str!("../../../extensions/examples/hello.js");
        let (mut extensions, mut receiver, dir) = started("hello", source);
        serve(&mut extensions, &mut receiver, |extensions| extensions.commands().next().is_some());
        let chat = Chat { server: "s".into(), target: "#x".into() };
        assert!(extensions.run("hello", "Ala", Some(chat.clone())) && !extensions.run("other", "", None));
        serve(&mut extensions, &mut receiver, |extensions| !extensions.dialogs.is_empty());
        assert!(extensions.dialogs[0].fields[0].text() == "Ala" && extensions.dialogs[0].from == "Hello (example)");
        drop(extensions.finish("go"));
        serve(&mut extensions, &mut receiver, |extensions| !extensions.dialogs.is_empty());
        assert_eq!((extensions.dialogs[0].send.as_str(), &extensions.dialogs[0].chat), ("Hello, Ala!", &Some(chat)));
        // Turning it off takes its commands and windows away.
        extensions.stop("hello-example");
        assert!(extensions.dialogs.is_empty() && extensions.commands().next().is_none());
        assert_eq!(Extensions::load(&dir).installed.len(), 1);
        extensions.remove("hello-example").unwrap();
        assert!(Extensions::load(&dir).installed.is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_example_store_offers_working_dice() {
        let store = Path::new(env!("CARGO_MANIFEST_DIR")).join("../extensions/examples/store");
        let found = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(store::browse(store.display().to_string(), None))
            .unwrap();
        let dice = found.iter().find(|found| found.manifest.id == "kostka").unwrap();
        let (mut extensions, mut receiver, dir) = started("dice", &dice.source);
        serve(&mut extensions, &mut receiver, |extensions| extensions.commands().next().is_some());
        let mut roll = |args: &str, extensions: &mut Extensions| {
            extensions.run("kostka", args, None);
            serve(extensions, &mut receiver, |extensions| !extensions.dialogs.is_empty());
            let title = extensions.dialogs[0].title.clone();
            // A second roll in the same window.
            if title.starts_with('🎲') {
                drop(extensions.finish("again"));
                serve(extensions, &mut receiver, |extensions| !extensions.dialogs.is_empty());
                assert!(extensions.dialogs[0].send.starts_with('🎲'));
            }
            drop(extensions.finish("ok"));
            title
        };
        for (args, start) in [("", "🎲 1k6: "), ("20", "🎲 1k20: "), ("2K6 + 3", "🎲 2k6+3: "), ("3d8-1", "🎲 3k8-1: ")] {
            let title = roll(args, &mut extensions);
            assert!(title.starts_with(start), "{args}: {title}");
        }
        let title = roll("2k6+3", &mut extensions);
        let (sum, parts) = title["🎲 2k6+3: ".len()..].split_once(" (").unwrap();
        assert_eq!(
            sum.parse::<u32>().unwrap(),
            parts.trim_end_matches(')').split(" + ").map(|part| part.parse::<u32>().unwrap()).sum::<u32>()
        );
        for bad in ["abc", "0k6", "21k6", "1", "1k1001"] {
            assert_eq!(roll(bad, &mut extensions), "Nie rozumiem tego rzutu", "{bad}");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_extension_gets_only_what_it_is_given() {
        let source = format!(
            r#"{HEAD}
            const seen = [typeof fetch, typeof require, typeof process, typeof std, typeof os, typeof __post].join();
            (async () => {{
                const fail = async (run) => {{ try {{ await run(); return "ok"; }} catch (error) {{ return error.message; }} }};
                const taken = await fail(() => luna.commands.register("join", "", () => {{}}));
                const bad = await fail(() => luna.commands.register("a b", "", () => {{}}));
                const {{ who }} = await luna.settings.get();
                await luna.ui.dialog({{ title: seen, text: [taken, bad, who].join("|"), link: "javascript:x" }});
            }})();"#
        );
        let (mut extensions, mut receiver, dir) = started("bounds", &source);
        serve(&mut extensions, &mut receiver, |extensions| !extensions.dialogs.is_empty());
        let dialog = &extensions.dialogs[0];
        assert_eq!(dialog.title, ["undefined"; 6].join(","));
        assert_eq!(dialog.text, "/join already exists|Command names are lowercase letters, digits, - and _ (up to 20)|x");
        assert!(dialog.link.is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Runs a script that must be stopped, and tells what the user sees then.
    fn stopped(name: &str, script: &str) -> String {
        let (mut extensions, mut receiver, dir) = started(name, &format!("{HEAD}\n{script}"));
        serve(&mut extensions, &mut receiver, |extensions| extensions.problems.contains_key("demo"));
        std::fs::remove_dir_all(dir).unwrap();
        extensions.problems["demo"].clone()
    }

    #[test]
    fn endless_loops_are_stopped() {
        stopped("loop", "for (;;) {}");
    }

    #[test]
    fn hunger_for_memory_is_stopped() {
        stopped("memory", "const all = []; for (;;) all.push(new Uint8Array(1e6));");
    }

    #[test]
    fn tasks_that_always_leave_another_are_stopped() {
        stopped("tasks", "const again = () => { Promise.resolve().then(again).catch(again); }; again();");
    }

    #[test]
    fn bad_manifests_are_refused() {
        let with =
            |more: &str| read_manifest(&format!(r#"/* luna-extension {{"id":"demo-ext","name":"n","version":"1","api":1{more}}} */"#));
        assert!(with("").is_ok() && with(r#","permissions":{"network":["a.b","a.b:8443"]}"#).is_ok());
        assert!(
            with(r#","permissions":{"network":["https://x/y"]}"#).is_err() && with(r#","settings":[{"key":"a b","type":"text"}]"#).is_err()
        );
        assert!(read_manifest("alert(1)").is_err());
        for bad in [r#""id":"../x","api":1"#, r#""id":"-x","api":1"#, r#""id":"ok","api":2"#] {
            assert!(read_manifest(&format!(r#"/* luna-extension {{{bad},"name":"n","version":"1"}} */"#)).is_err(), "{bad}");
        }
    }
}
