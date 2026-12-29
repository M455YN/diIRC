use futures::{channel::mpsc, SinkExt, Stream, StreamExt};
use irc::client::prelude::{Capability, Client, Config};
use irc::client::Sender;

#[derive(Debug, Clone, Hash)]
pub struct Settings {
    pub server_id: String,
    /// Different for every connection: Iced restarts a subscription when its data changes.
    pub attempt: u32,
    pub host: String,
    pub port: u16,
    pub tls: bool,
    pub nick: String,
    pub password: String,
    pub channels: Vec<String>,
}

/// An event with the server and the connection attempt it belongs to.
#[derive(Debug, Clone)]
pub struct Update {
    pub server_id: String,
    pub attempt: u32,
    pub event: Event,
}

#[derive(Debug, Clone)]
pub enum Event {
    Ready(Sender),
    Received(Box<irc::proto::Message>),
    Closed(String),
}

pub fn connect(settings: &Settings) -> impl Stream<Item = Update> + use<> {
    let settings = settings.clone();
    let (server_id, attempt) = (settings.server_id.clone(), settings.attempt);
    iced::stream::channel(100, async move |mut output: mpsc::Sender<Event>| {
        let reason = match run(settings, &mut output).await {
            Ok(()) => "Connection closed".to_string(),
            Err(error) => error.to_string(),
        };
        let _ = output.send(Event::Closed(reason)).await;
    })
    .map(move |event| Update { server_id: server_id.clone(), attempt, event })
}

async fn run(settings: Settings, output: &mut mpsc::Sender<Event>) -> irc::error::Result<()> {
    let mut client = Client::from_config(Config {
        alt_nicks: vec![format!("{}_", settings.nick)],
        nickname: Some(settings.nick),
        password: Some(settings.password).filter(|p| !p.is_empty()),
        server: Some(settings.host),
        port: Some(settings.port),
        use_tls: Some(settings.tls),
        channels: settings.channels,
        ping_time: Some(15),
        ping_timeout: Some(30),
        ..Config::default()
    })
    .await?;
    client.send_cap_req(&[Capability::ServerTime])?;
    client.identify()?;
    let _ = output.send(Event::Ready(client.sender())).await;

    let mut stream = client.stream()?;
    while let Some(message) = stream.next().await {
        if output.send(Event::Received(Box::new(message?))).await.is_err() {
            break;
        }
    }
    Ok(())
}
