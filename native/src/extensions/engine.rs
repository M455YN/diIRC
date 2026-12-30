//! Runs one extension on its own thread, in QuickJS: without files, network or anything of the app. It talks to the app
//! only through the messages of `src/lib/extensions/sdk.js`, the same file that the Tauri client uses.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use futures::channel::mpsc::UnboundedSender;
use rquickjs::context::EvalOptions;
use rquickjs::{qjs, CatchResultExt, Context, Ctx, Function, Runtime};
use serde_json::{json, Value};
use url::{form_urlencoded, quirks, Url};

use crate::view::t;

const SDK: &str = include_str!("../../../src/lib/extensions/sdk.js");
/// What the SDK expects of a page.
const PAGE: &str = r#"
globalThis.window = globalThis;
globalThis.console = { log() {}, info() {}, warn() {}, error() {}, debug() {} };
{
  const post = __post;
  delete globalThis.__post;
  globalThis.parent = { postMessage: (message) => post(JSON.stringify(message)) };
  let listener = null;
  globalThis.addEventListener = (_, run) => { listener ??= run; };
  globalThis.__deliver = (text) => listener({ source: parent, data: JSON.parse(text) });
}
"#;
/// `URL` and `URLSearchParams`, as in a browser.
const URL: &str = include_str!("url.js");
const MEMORY: usize = 64 * 1024 * 1024;
const STACK: usize = 256 * 1024;
/// How long an extension may calculate without a break.
const TURN: Duration = Duration::from_secs(5);
/// Calls that wait for an answer at the same time.
const MAX_CALLS: usize = 64;
const MAX_MESSAGE: usize = 4 * 1024 * 1024;

/// What an extension does.
#[derive(Debug, Clone)]
pub struct Event {
    pub id: String,
    /// Which start of the extension it comes from.
    pub start: u64,
    pub what: What,
}

#[derive(Debug, Clone)]
pub enum What {
    Call {
        call: u64,
        method: String,
        params: Value,
    },
    /// It could not be started.
    Failed(String),
}

/// A running extension. Dropping it stops the thread.
pub struct Engine {
    pub start: u64,
    orders: mpsc::Sender<String>,
    calls: Arc<AtomicUsize>,
    stopped: Arc<AtomicBool>,
}

impl Engine {
    pub fn new(id: &str, start: u64, source: String, events: UnboundedSender<Event>) -> Self {
        let (orders, inbox) = mpsc::channel();
        let (calls, stopped) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicBool::new(false)));
        let (id, shared) = (id.to_string(), (calls.clone(), stopped.clone()));
        std::thread::spawn(move || {
            let tell = |what| drop(events.unbounded_send(Event { id: id.clone(), start, what }));
            let post = {
                let (events, id) = (events.clone(), id.clone());
                move |what| drop(events.unbounded_send(Event { id: id.clone(), start, what }))
            };
            if let Err(error) = run(&source, &inbox, post, shared.0, shared.1) {
                tell(What::Failed(error));
            }
        });
        Self { start, orders, calls, stopped }
    }

    pub fn answer(&self, call: u64, result: Result<Value, String>) {
        self.calls.fetch_sub(1, Ordering::Relaxed);
        let message = match result {
            Ok(result) => json!({ "luna": 1, "reply": true, "id": call, "result": result }),
            Err(error) => json!({ "luna": 1, "reply": true, "id": call, "error": error }),
        };
        let _ = self.orders.send(message.to_string());
    }

    pub fn command(&self, name: &str, args: &str) {
        let _ = self.orders.send(json!({ "luna": 1, "event": "command", "name": name, "args": args }).to_string());
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::Relaxed);
    }
}

/// Reads an address, changes one part of it if asked to, and gives all its parts in the order of url.js.
fn parts(href: String, base: Option<String>, part: Option<String>, value: String) -> Option<Vec<String>> {
    let base = match base {
        Some(base) => Some(Url::parse(&base).ok()?),
        None => None,
    };
    let mut url = Url::options().base_url(base.as_ref()).parse(&href).ok()?;
    match part.as_deref() {
        Some("href") => quirks::set_href(&mut url, &value).ok()?,
        Some("protocol") => quirks::set_protocol(&mut url, &value).ok()?,
        Some("username") => quirks::set_username(&mut url, &value).ok()?,
        Some("password") => quirks::set_password(&mut url, &value).ok()?,
        Some("host") => quirks::set_host(&mut url, &value).ok()?,
        Some("hostname") => quirks::set_hostname(&mut url, &value).ok()?,
        Some("port") => quirks::set_port(&mut url, &value).ok()?,
        Some("pathname") => quirks::set_pathname(&mut url, &value),
        Some("search") => quirks::set_search(&mut url, &value),
        Some("hash") => quirks::set_hash(&mut url, &value),
        _ => {}
    }
    let origin = quirks::origin(&url);
    let rest = [
        quirks::protocol,
        quirks::username,
        quirks::password,
        quirks::host,
        quirks::hostname,
        quirks::port,
        quirks::pathname,
        quirks::search,
        quirks::hash,
    ];
    Some([quirks::href(&url).to_string(), origin].into_iter().chain(rest.iter().map(|part| part(&url).to_string())).collect())
}

fn query(text: String) -> Vec<Vec<String>> {
    form_urlencoded::parse(text.as_bytes()).map(|(name, value)| vec![name.into(), value.into()]).collect()
}

fn form(pairs: Vec<Vec<String>>) -> String {
    form_urlencoded::Serializer::new(String::new())
        .extend_pairs(pairs.iter().filter_map(|pair| Some((pair.first()?, pair.get(1)?))))
        .finish()
}

/// Runs one waiting task. False when there was none. `Ctx::drain_jobs` runs all of them, so tasks that always leave
/// another would never give the thread back.
fn run_job(ctx: &Ctx) -> bool {
    let mut owner = std::ptr::null_mut();
    // SAFETY: the context is alive and locked by `Context::with`, and so is its runtime.
    let result = unsafe { qjs::JS_ExecutePendingJob(qjs::JS_GetRuntime(ctx.as_raw().as_ptr()), &mut owner) };
    if result < 0 {
        // Takes the error, so that the next task starts without it.
        drop(ctx.catch());
    }
    result != 0
}

fn run(
    source: &str,
    inbox: &mpsc::Receiver<String>,
    tell: impl Fn(What) + 'static,
    calls: Arc<AtomicUsize>,
    stopped: Arc<AtomicBool>,
) -> Result<(), String> {
    let text = |error: rquickjs::Error| error.to_string();
    let runtime = Runtime::new().map_err(text)?;
    runtime.set_memory_limit(MEMORY);
    runtime.set_max_stack_size(STACK);
    let until = Rc::new(Cell::new(Instant::now() + TURN));
    let deadline = until.clone();
    runtime.set_interrupt_handler(Some(Box::new(move || stopped.load(Ordering::Relaxed) || Instant::now() > deadline.get())));
    let context = Context::full(&runtime).map_err(text)?;

    let post = move |message: String| {
        let Some(message) =
            Some(message).filter(|message| message.len() <= MAX_MESSAGE).and_then(|text| serde_json::from_str::<Value>(&text).ok())
        else {
            return;
        };
        let (Some(call), Some(method)) = (message["id"].as_u64(), message["method"].as_str()) else { return };
        // A call too many never gets an answer.
        if calls.fetch_add(1, Ordering::Relaxed) >= MAX_CALLS {
            calls.fetch_sub(1, Ordering::Relaxed);
            return;
        }
        tell(What::Call { call, method: method.into(), params: message["params"].clone() });
    };
    context.with(|ctx| {
        ctx.globals().set("__post", Function::new(ctx.clone(), post).map_err(text)?).map_err(text)?;
        ctx.globals().set("__url", Function::new(ctx.clone(), parts).map_err(text)?).map_err(text)?;
        ctx.globals().set("__query", Function::new(ctx.clone(), query).map_err(text)?).map_err(text)?;
        ctx.globals().set("__form", Function::new(ctx.clone(), form).map_err(text)?).map_err(text)?;
        for script in [PAGE, URL, SDK, source] {
            // Not strict, like a script on a page.
            let mut options = EvalOptions::default();
            options.strict = false;
            ctx.eval_with_options::<(), _>(script, options).catch(&ctx).map_err(|error| error.to_string())?;
        }
        Ok::<_, String>(())
    })?;
    // Errors inside stay inside, but one that never finishes is stopped.
    let work = || {
        while Instant::now() <= until.get() {
            if !context.with(|ctx| run_job(&ctx)) {
                return Ok(());
            }
        }
        Err(t(
            "The extension was stopped, because it worked too long without a break",
            "Rozszerzenie zatrzymano, bo zbyt długo pracowało bez przerwy",
        )
        .to_string())
    };
    work()?;
    // Ends when the app lets go of the extension.
    while let Ok(message) = inbox.recv() {
        until.set(Instant::now() + TURN);
        context.with(|ctx| {
            if let Ok(deliver) = ctx.globals().get::<_, Function>("__deliver") {
                let _ = deliver.call::<_, ()>((message,)).catch(&ctx);
            }
        });
        work()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_work_like_in_a_browser() {
        let seen = Rc::new(std::cell::RefCell::new(Vec::new()));
        let calls = seen.clone();
        let (orders, inbox) = mpsc::channel();
        drop(orders);
        let tell = move |what| {
            if let What::Call { method, params, .. } = what {
                calls.borrow_mut().push((method, params));
            }
        };
        run(include_str!("url_check.js"), &inbox, tell, Arc::default(), Arc::default()).unwrap();
        let failed = seen.borrow().iter().find(|(method, _)| method == "http.request").map(|(_, params)| params.clone());
        assert_eq!(failed, Some(json!([])));
    }
}
