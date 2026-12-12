pub mod engine;
pub mod games_page;
pub mod logs_page;
pub mod setup_page;
pub mod view_games;
pub mod view_logs;
pub mod view_setup;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tab {
    #[default]
    Setup,
    Games,
    Logs,
}

impl Tab {
    pub const ALL: [Tab; 3] = [Tab::Setup, Tab::Games, Tab::Logs];

    pub fn title(self) -> &'static str {
        match self {
            Tab::Setup => "Setup",
            Tab::Games => "Games",
            Tab::Logs => "Logs",
        }
    }

    pub fn placeholder(self) -> &'static str {
        match self {
            Tab::Setup => "Setup: placeholder. The page is not built yet.",
            Tab::Games => "Games: placeholder. The page is not built yet.",
            Tab::Logs => "Logs: placeholder. The page is not built yet.",
        }
    }
}

#[derive(Debug, Default, Clone)]
pub struct App {
    pub active: Tab,
    pub now: u64,
    pub ticks: u64,
    pub games: games_page::GamesState,
    pub setup: setup_page::SetupState,
    pub logs: logs_page::LogsState,
}

#[derive(Debug, Clone)]
pub enum Message {
    Select(Tab),
    Tick(u64),
    Games(games_page::Msg),
    Setup(setup_page::Msg),
    Logs(logs_page::Msg),
    SwitchSaved(Result<(), String>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    LoadRows { filter: String },
    SetSwitch { appid: u32, on: bool },
    Undo(u32),
    RunSetup(setup_page::SetupKind),
    LoadLogs,
    Copy(String),
}

pub fn update(app: &mut App, message: Message) -> Vec<Effect> {
    use Effect as E;
    match message {
        Message::Select(tab) => {
            app.active = tab;
            match tab {
                Tab::Games => vec![E::LoadRows {
                    filter: app.games.filter.clone(),
                }],
                Tab::Logs => vec![E::LoadLogs],
                Tab::Setup => vec![],
            }
        }
        Message::Tick(now) => {
            app.now = now;
            app.ticks += 1;
            if app.active == Tab::Logs {
                vec![E::LoadLogs]
            } else {
                vec![]
            }
        }
        Message::Games(message) => games_page::update(&mut app.games, message)
            .map(|a| match a {
                games_page::Action::LoadRows { filter } => E::LoadRows { filter },
                games_page::Action::SetSwitch { appid, on } => E::SetSwitch { appid, on },
                games_page::Action::Undo(id) => E::Undo(id),
            })
            .into_iter()
            .collect(),
        Message::Setup(message) => setup_page::update(&mut app.setup, message)
            .map(|a| match a {
                setup_page::Action::RunSetup(kind) => E::RunSetup(kind),
            })
            .into_iter()
            .collect(),
        Message::Logs(message) => logs_page::update(&mut app.logs, message)
            .map(|a| match a {
                logs_page::Action::Load => E::LoadLogs,
                logs_page::Action::Copy(text) => E::Copy(text),
            })
            .into_iter()
            .collect(),
        Message::SwitchSaved(Ok(())) => vec![E::LoadRows {
            filter: app.games.filter.clone(),
        }],
        Message::SwitchSaved(Err(error)) => {
            app.games.error = Some(error);
            vec![]
        }
    }
}
