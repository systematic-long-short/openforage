mod campaign_screen;
mod change_screen;
mod earnings;
mod export;
mod first_run;
mod keys;
mod palette;
mod panels;
mod progress_screen;
mod rules;
mod signals;
mod supervisor_screen;
mod tables;
mod thread_screen;
mod view;
mod views_screen;
mod why;

use std::collections::VecDeque;
use std::io::{self, Stdout};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use forager_core::{Kernel, supervisor};
use forager_types::Exit;
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::crossterm::execute;
use ratatui::crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use serde_json::{Value, json};

pub(crate) const REFRESH: Duration = Duration::from_secs(5);
const FIRST_RUN_SCREEN: u8 = 30;
const DECLINED: &str =
    "You declined OpenForage's Terms and Conditions. Nothing runs and nothing is sent.";
const TICK: Duration = Duration::from_millis(200);
const READ_ONLY: &str = "read";
const WAKE_LOG: &str = "lead-wake.log";
const ASKING_LINK: &str = "Asking the server for a one-time link to your dashboard…";
const WHY_NEEDS: &str = "Type /why and a submission id (4 characters or more) or a reason code.";
const LEAD_WAKE: &str = "the person asked";
const SAMPLES: usize = 60;
const NO_OTHER_CHANGE: &str = "There is no other change that way.";
const NOT_YET_SLASH: &str =
    "That slash command is not in this build yet; /help lists the ones that are.";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Agent {
    Lead,
    Signals,
    Views,
}

impl Agent {
    const fn index(self) -> u8 {
        match self {
            Self::Lead => 0,
            Self::Signals => 1,
            Self::Views => 2,
        }
    }

    const fn next(self) -> Self {
        match self {
            Self::Lead => Self::Signals,
            Self::Signals => Self::Views,
            Self::Views => Self::Lead,
        }
    }

    const fn previous(self) -> Self {
        match self {
            Self::Lead => Self::Views,
            Self::Signals => Self::Lead,
            Self::Views => Self::Signals,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Panel {
    Help,
    Playbook,
    Threads,
    Budget,
    Settings,
    Models,
    Connect,
    Agents,
    Earnings,
    Why,
    Rules,
    Supervisor,
    Export,
    Experiments,
    Algorithms,
    Pipelines,
    Change,
    Campaign,
    Progress,
    ThreadInspect,
}

impl Panel {
    const fn index(self) -> u8 {
        match self {
            Self::Help => 10,
            Self::Playbook => 11,
            Self::Threads => 12,
            Self::Budget => 13,
            Self::Settings => 14,
            Self::Models => 15,
            Self::Connect => 16,
            Self::Agents => 17,
            Self::Earnings => 18,
            Self::Why => 19,
            Self::Rules => 20,
            Self::Supervisor => 21,
            Self::Export => 22,
            Self::Experiments => 23,
            Self::Algorithms => 24,
            Self::Pipelines => 25,
            Self::Change => 26,
            Self::Campaign => 27,
            Self::Progress => 28,
            Self::ThreadInspect => 29,
        }
    }

    pub(crate) const fn title(self) -> &'static str {
        match self {
            Self::Help => "help",
            Self::Playbook => "/playbook",
            Self::Threads => "search threads",
            Self::Budget => "budget",
            Self::Settings => "settings",
            Self::Models => "models",
            Self::Connect => "connect",
            Self::Agents => "agents",
            Self::Earnings => "earnings",
            Self::Why => "why",
            Self::Rules => "your rules",
            Self::Supervisor => "supervisor",
            Self::Export => "export the wallet key",
            Self::Experiments => "experiments",
            Self::Algorithms => "search algorithms",
            Self::Pipelines => "views pipelines",
            Self::Change => "playbook change",
            Self::Campaign => "research campaign",
            Self::Progress => "progress",
            Self::ThreadInspect => "inspect thread",
        }
    }

    pub(crate) const fn place(self) -> &'static str {
        match self {
            Self::Playbook => "~/.forager/playbook",
            Self::Budget => "spend resets when the budget day starts",
            Self::Settings => "a person only · not an MCP tool",
            Self::Earnings => "the central ledger, through the library",
            Self::Why => "every reason comes from the library's reason catalogue",
            Self::Rules => "your files: only you edit them",
            Self::Supervisor => "the agent cannot change this screen",
            Self::Export => "person-only action",
            Self::Experiments => "judged by the supervisor",
            Self::Algorithms => "templates can be forked, never edited or retired",
            Self::Progress => "a score, never money",
            Self::ThreadInspect => "one thread's settings, funnel and experiments",
            Self::Help
            | Self::Threads
            | Self::Models
            | Self::Connect
            | Self::Agents
            | Self::Pipelines
            | Self::Change
            | Self::Campaign => "",
        }
    }

    fn named(command: &str) -> Option<Self> {
        match command {
            "/help" => Some(Self::Help),
            "/playbook" => Some(Self::Playbook),
            "/threads" => Some(Self::Threads),
            "/budget" => Some(Self::Budget),
            "/settings" => Some(Self::Settings),
            "/models" => Some(Self::Models),
            "/connect" | "/login" => Some(Self::Connect),
            "/agents" | "/miners" => Some(Self::Agents),
            "/earnings" => Some(Self::Earnings),
            "/rules" => Some(Self::Rules),
            "/wallet export" => Some(Self::Export),
            "/experiments" => Some(Self::Experiments),
            "/algorithms" => Some(Self::Algorithms),
            "/pipelines" => Some(Self::Pipelines),
            "/campaign" => Some(Self::Campaign),
            "/progress" => Some(Self::Progress),
            _ => None,
        }
    }
}

pub(crate) struct FirstRun {
    pub(crate) step: u8,
    pub(crate) scroll: u16,
    pub(crate) chosen: usize,
    pub(crate) typing: bool,
    pub(crate) typed: String,
    pub(crate) busy: Option<String>,
}

impl FirstRun {
    const fn new() -> Self {
        Self {
            step: 1,
            scroll: 0,
            chosen: 0,
            typing: false,
            typed: String::new(),
            busy: None,
        }
    }

    fn at(&mut self, step: u8) {
        self.step = step;
        self.chosen = 0;
        self.typing = false;
        self.typed.clear();
        self.busy = None;
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Keys {
    Typing,
    AfterCtrlX,
    Leaving,
}

pub(crate) enum Note {
    View(u8, Value),
    Failed(String),
    Asked(Result<(), String>),
    Woke(Option<i32>),
    Done(Result<String, String>),
    Step(Result<u8, String>),
    Acted(Result<String, String>),
}

pub(crate) struct App {
    pub(crate) agent: Agent,
    pub(crate) panel: Option<Panel>,
    pub(crate) panel_view: Option<Value>,
    pub(crate) view: Option<Value>,
    pub(crate) signals: Option<Value>,
    pub(crate) views: Option<Value>,
    pub(crate) rates: VecDeque<u64>,
    pub(crate) failure: Option<String>,
    pub(crate) input: String,
    pub(crate) sidebar: bool,
    pub(crate) thinking: bool,
    pub(crate) notice: Option<String>,
    pub(crate) export_last4: Option<String>,
    pub(crate) first_run: Option<FirstRun>,
    pub(crate) first_view: Option<Value>,
    pub(crate) table: tables::Table,
    farewell: Option<String>,
    palette: Option<(String, usize)>,
    last_tried: Option<(Instant, u64)>,
    keys: Keys,
    keymap: keys::KeyMap,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum StartTarget {
    Lead,
    Signals,
    Views,
    Supervisor,
}

struct Screen {
    terminal: Terminal<CrosstermBackend<Stdout>>,
}

impl Screen {
    fn open() -> io::Result<Self> {
        enable_raw_mode()?;
        let mut stdout = io::stdout();
        execute!(stdout, EnterAlternateScreen)?;
        Ok(Self {
            terminal: Terminal::new(CrosstermBackend::new(stdout))?,
        })
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        let _ = disable_raw_mode();
        let _ = execute!(self.terminal.backend_mut(), LeaveAlternateScreen);
        let _ = self.terminal.show_cursor();
    }
}

pub(crate) struct Wiring {
    pub(crate) notes: Sender<Note>,
    refresh: Sender<()>,
    shown: Arc<AtomicU8>,
    asked: Arc<Mutex<Value>>,
    turn: Arc<Mutex<Option<Child>>>,
}

/// Opens the terminal UI on the Lead's screen until the person leaves it.
#[must_use]
pub fn run() -> Exit {
    run_at(StartTarget::Lead)
}

/// Opens the terminal UI focused on a specific agent tab or the Supervisor screen.
#[must_use]
pub fn run_at(target: StartTarget) -> Exit {
    match session(target) {
        Ok(()) => Exit::Done,
        Err(error) => {
            eprintln!("forager: the terminal UI stopped: {error}");
            Exit::Failed
        }
    }
}

fn session(target: StartTarget) -> io::Result<()> {
    let (start_agent, start_panel, start_screen) = match target {
        StartTarget::Lead => (Agent::Lead, None, Agent::Lead.index()),
        StartTarget::Signals => (Agent::Signals, None, Agent::Signals.index()),
        StartTarget::Views => (Agent::Views, None, Agent::Views.index()),
        StartTarget::Supervisor => (Agent::Lead, Some(Panel::Supervisor), Panel::Supervisor.index()),
    };
    let (notes, inbox) = mpsc::channel();
    let (refresh, wanted) = mpsc::channel();
    let shown = Arc::new(AtomicU8::new(start_screen));
    let asked = Arc::new(Mutex::new(json!({})));
    let refresher = (notes.clone(), Arc::clone(&shown), Arc::clone(&asked));
    thread::spawn(move || refresh_loop(&refresher.0, &wanted, &refresher.1, &refresher.2));
    let wiring = Wiring {
        notes,
        refresh,
        shown,
        asked,
        turn: Arc::new(Mutex::new(None)),
    };
    let mut screen = Screen::open()?;
    let mut app = App {
        agent: start_agent,
        panel: start_panel,
        panel_view: None,
        view: None,
        signals: None,
        views: None,
        rates: VecDeque::new(),
        failure: None,
        input: String::new(),
        sidebar: true,
        thinking: false,
        notice: None,
        export_last4: None,
        first_run: None,
        first_view: None,
        table: tables::Table::default(),
        farewell: None,
        palette: None,
        last_tried: None,
        keys: Keys::Typing,
        keymap: keys::KeyMap::load(),
    };
    while app.keys != Keys::Leaving {
        screen.terminal.draw(|frame| draw(frame, &app))?;
        drain(&mut app, &inbox, &wiring.refresh);
        follow_first_run(&mut app, &wiring);
        if event::poll(TICK)?
            && let Event::Key(key) = event::read()?
        {
            handle(&mut app, key, &wiring);
        }
    }
    drop(screen);
    if let Some(said) = app.farewell {
        println!("{said}");
    }
    Ok(())
}

fn needs_first_run(view: &Value) -> bool {
    view["set_up"].as_bool() == Some(false) || view["has_wallet"].as_bool() == Some(false)
}

fn follow_first_run(app: &mut App, wiring: &Wiring) {
    if app.first_run.is_none() && app.view.as_ref().is_some_and(needs_first_run) {
        app.first_run = Some(FirstRun::new());
    }
    let wanted = if app.first_run.is_some() {
        FIRST_RUN_SCREEN
    } else {
        return;
    };
    if wiring.shown.swap(wanted, Ordering::Relaxed) != wanted {
        let _ = wiring.refresh.send(());
    }
}

fn draw(frame: &mut ratatui::Frame<'_>, app: &App) {
    if let Some(run) = app.first_run.as_ref() {
        return first_run::draw(frame, app, run);
    }
    match (app.panel, app.agent) {
        (Some(panel), _) => panels::draw(frame, app, panel),
        (None, Agent::Lead) => view::draw(frame, app),
        (None, Agent::Signals) => signals::draw_signals(frame, app),
        (None, Agent::Views) => signals::draw_views(frame, app),
    }
    if let Some((query, chosen)) = &app.palette {
        palette::draw(frame, query, *chosen);
    }
}

fn read_name(shown: u8) -> &'static str {
    match shown {
        1 => "signals.view",
        2 => "views.view",
        11 => "playbook.show",
        12 => "threads.list",
        14 => "settings.read",
        15 | 16 => "models.view",
        18 => "earnings.view",
        19 => "why.any",
        20 => "rules.read",
        21 => "supervisor.view",
        FIRST_RUN_SCREEN => "first_run.view",
        22 => "wallet.show",
        23 => "experiments.view",
        24 => "algorithms.view",
        25 => "pipelines.view",
        26 => "playbook.change",
        27 => "campaign.view",
        28 => "objective.read",
        29 => "threads.inspect",
        _ => "lead.view",
    }
}

fn read_args(screen: u8, asked: &Mutex<Value>) -> Value {
    if screen == Panel::Why.index()
        || screen == Panel::Change.index()
        || screen == Panel::ThreadInspect.index()
    {
        asked.lock().unwrap_or_else(PoisonError::into_inner).clone()
    } else {
        json!({})
    }
}

fn wait(wanted: &Receiver<()>, screen: u8) -> bool {
    if screen == Panel::Why.index() {
        return wanted.recv().is_ok();
    }
    !matches!(
        wanted.recv_timeout(REFRESH),
        Err(mpsc::RecvTimeoutError::Disconnected)
    )
}

fn refresh_loop(
    notes: &Sender<Note>,
    wanted: &Receiver<()>,
    shown: &AtomicU8,
    asked: &Mutex<Value>,
) {
    let mut kernel = Kernel::start();
    loop {
        let screen = shown.load(Ordering::Relaxed);
        let note = match kernel.as_mut() {
            Ok(kernel) => match kernel.call(read_name(screen), read_args(screen, asked)) {
                Ok(Ok(value)) => Note::View(screen, value),
                Ok(Err(failure)) => Note::Failed(failure.message),
                Err(error) => Note::Failed(error.to_string()),
            },
            Err(error) => Note::Failed(error.to_string()),
        };
        if notes.send(note).is_err() || !wait(wanted, screen) {
            return;
        }
    }
}

fn drain(app: &mut App, inbox: &Receiver<Note>, refresh: &Sender<()>) {
    while let Ok(note) = inbox.try_recv() {
        match note {
            Note::View(screen, value) => take_view(app, screen, value),
            Note::Failed(reason) => app.failure = Some(reason),
            Note::Asked(Err(reason)) => {
                app.thinking = false;
                app.notice = Some(reason);
            }
            Note::Asked(Ok(())) => {
                let _ = refresh.send(());
            }
            Note::Woke(code) => {
                app.thinking = false;
                if code != Some(0) {
                    app.notice = Some(format!(
                        "The Lead's turn ended without an answer (exit {}); its log is ~/.forager/logs/{WAKE_LOG}.",
                        exit_text(code)
                    ));
                }
                let _ = refresh.send(());
            }
            Note::Step(outcome) => stepped(app, outcome, refresh),
            Note::Acted(outcome) => {
                app.notice = Some(outcome.unwrap_or_else(|reason| reason));
                let _ = refresh.send(());
            }
            Note::Done(outcome) => {
                app.panel = None;
                app.export_last4 = None;
                app.notice = Some(outcome.unwrap_or_else(|reason| reason));
                let _ = refresh.send(());
            }
        }
    }
}

fn take_view(app: &mut App, screen: u8, value: Value) {
    app.failure = None;
    if screen == FIRST_RUN_SCREEN {
        app.first_view = Some(value);
        return;
    }
    if app.panel.is_some_and(|panel| panel.index() == screen) {
        app.panel_view = Some(value);
    } else if screen == Agent::Signals.index() {
        sample(app, &value);
        app.signals = Some(value);
    } else if screen == Agent::Views.index() {
        app.views = Some(value);
    } else {
        app.view = Some(value);
    }
}

fn sample(app: &mut App, value: &Value) {
    let Some(tried) = value["signals"]["tried"].as_u64() else {
        return;
    };
    let now = Instant::now();
    if let Some((then, before)) = app.last_tried {
        let millis = u64::try_from(now.duration_since(then).as_millis())
            .unwrap_or(u64::MAX)
            .max(1);
        app.rates
            .push_back(tried.saturating_sub(before).saturating_mul(1000) / millis);
        while app.rates.len() > SAMPLES {
            app.rates.pop_front();
        }
    }
    app.last_tried = Some((now, tried));
}

fn exit_text(code: Option<i32>) -> String {
    code.map_or_else(|| "stopped".to_owned(), |value| value.to_string())
}

fn open(app: &mut App, panel: Panel, wiring: &Wiring) {
    app.panel = Some(panel);
    app.export_last4 = None;
    app.panel_view = None;
    app.table = tables::Table::default();
    wiring.shown.store(panel.index(), Ordering::Relaxed);
    if matches!(panel, Panel::Models | Panel::Connect) {
        let refresh = wiring.refresh.clone();
        thread::spawn(move || {
            let _ = supervisor::ensure();
            let _ = refresh.send(());
        });
    } else {
        let _ = wiring.refresh.send(());
    }
}

fn refresh_earnings(wiring: &Wiring) {
    let refresh = wiring.refresh.clone();
    thread::spawn(move || {
        let _ = Kernel::start().and_then(|mut kernel| kernel.call("earnings.summary", json!({})));
        let _ = refresh.send(());
    });
}

fn export_enter(app: &mut App, wiring: &Wiring) {
    let typed = app.input.trim().to_owned();
    app.input.clear();
    if typed.is_empty() {
        return;
    }
    let Some(last4) = app.export_last4.clone() else {
        app.export_last4 = Some(typed);
        return;
    };
    let notes = wiring.notes.clone();
    thread::spawn(move || {
        let args = json!({"path": typed, "last4": last4, "confirmed": true});
        let outcome =
            match Kernel::start().and_then(|mut kernel| kernel.call("wallet.export", args)) {
                Ok(Ok(value)) => Ok(format!(
                    "Written to {} (owner-only). Keep it somewhere safe and offline.",
                    value["path"].as_str().unwrap_or("—")
                )),
                Ok(Err(failure)) => Err(failure.message),
                Err(error) => Err(error.to_string()),
            };
        let _ = notes.send(Note::Done(outcome));
    });
}

fn dashboard_link(app: &mut App, wiring: &Wiring) {
    app.notice = Some(ASKING_LINK.to_owned());
    let notes = wiring.notes.clone();
    thread::spawn(move || {
        let outcome =
            match Kernel::start().and_then(|mut kernel| kernel.call("dashboard.link", json!({}))) {
                Ok(Ok(value)) => Ok(linked(&value)),
                Ok(Err(failure)) => Err(failure.message),
                Err(error) => Err(error.to_string()),
            };
        let _ = notes.send(Note::Done(outcome));
    });
}

fn linked(value: &Value) -> String {
    let url = value["url"].as_str().unwrap_or_default();
    open_url(url);
    let until = value["expires_at"]
        .as_str()
        .and_then(|at| at.get(11..19))
        .unwrap_or("—");
    format!(
        "Opening {url} · the link works once and ends in 60 seconds; if no browser opens, copy it. Your key never leaves this machine. Expires {until} UTC."
    )
}

fn ask_change(app: &mut App, args: Value, wiring: &Wiring) {
    *wiring.asked.lock().unwrap_or_else(PoisonError::into_inner) = args;
    open(app, Panel::Change, wiring);
}

fn step_change(app: &mut App, code: KeyCode, wiring: &Wiring) {
    let side = if code == KeyCode::Left {
        "previous"
    } else {
        "next"
    };
    let target = app
        .panel_view
        .as_ref()
        .map(|view| view[side].clone())
        .filter(Value::is_object);
    match target {
        Some(args) => {
            app.notice = None;
            ask_change(app, args, wiring);
        }
        None => app.notice = Some(NO_OTHER_CHANGE.to_owned()),
    }
}

fn ask_why(app: &mut App, asked: &str, wiring: &Wiring) {
    if asked.is_empty() {
        app.notice = Some(WHY_NEEDS.to_owned());
        return;
    }
    *wiring.asked.lock().unwrap_or_else(PoisonError::into_inner) = json!({"ref": asked});
    open(app, Panel::Why, wiring);
}

fn close(app: &mut App, wiring: &Wiring) {
    app.panel = None;
    app.export_last4 = None;
    app.input.clear();
    app.panel_view = None;
    app.table = tables::Table::default();
    wiring.shown.store(app.agent.index(), Ordering::Relaxed);
    let _ = wiring.refresh.send(());
}

fn switch(app: &mut App, agent: Agent, wiring: &Wiring) {
    app.panel = None;
    app.agent = agent;
    app.notice = None;
    wiring.shown.store(agent.index(), Ordering::Relaxed);
    let _ = wiring.refresh.send(());
}

fn handle(app: &mut App, key: KeyEvent, wiring: &Wiring) {
    if key.kind != KeyEventKind::Press {
        return;
    }
    let control = key.modifiers.contains(KeyModifiers::CONTROL);
    if app.first_run.is_some() {
        first_key(app, key.code, control, wiring);
        return;
    }
    if app.palette.is_some() {
        palette_key(app, key.code, control, wiring);
        return;
    }
    if app.keys == Keys::AfterCtrlX {
        app.keys = Keys::Typing;
        after_ctrl_x(app, key.code, wiring);
        return;
    }
    if !control && app.input.is_empty() && tables::key(app, key.code, wiring) {
        return;
    }
    if app.keymap.matches("palette", "ctrl+p", key.code, key.modifiers) {
        app.palette = Some((String::new(), 0));
        return;
    }
    if app.keymap.matches("supervisor", "ctrl+\\", key.code, key.modifiers) {
        open(app, Panel::Supervisor, wiring);
        return;
    }
    if app.keymap.matches("effort", "ctrl+t", key.code, key.modifiers) {
        cycle_effort(app, wiring);
        return;
    }
    if app.input.is_empty() && app.keymap.matches("help", "?", key.code, key.modifiers) {
        open(app, Panel::Help, wiring);
        return;
    }
    match key.code {
        KeyCode::Char('c') if control => app.keys = Keys::Leaving,
        KeyCode::Char('x') if control => app.keys = Keys::AfterCtrlX,
        KeyCode::Tab => switch(app, app.agent.next(), wiring),
        KeyCode::BackTab => switch(app, app.agent.previous(), wiring),
        KeyCode::Esc if app.panel.is_some() => close(app, wiring),
        KeyCode::Esc => interrupt(app, &wiring.turn),
        KeyCode::Left | KeyCode::Right
            if app.input.is_empty() && app.panel == Some(Panel::Change) =>
        {
            step_change(app, key.code, wiring);
        }
        KeyCode::Char('r') if app.input.is_empty() && app.panel == Some(Panel::Earnings) => {
            refresh_earnings(wiring);
        }
        KeyCode::Char('r' | 'c') if app.input.is_empty() && app.panel == Some(Panel::Rules) => {
            let _ = wiring.refresh.send(());
        }
        KeyCode::Char('p' | 'r' | 'e')
            if app.input.is_empty() && app.panel == Some(Panel::Campaign) =>
        {
            campaign_screen::key(app, key.code, wiring);
        }
        KeyCode::Enter if app.panel == Some(Panel::Export) => export_enter(app, wiring),
        KeyCode::Up | KeyCode::Down if app.input.is_empty() && views_screen::shown(app) => {
            views_screen::step(app, key.code);
        }
        KeyCode::Enter if app.input.is_empty() && views_screen::shown(app) => {
            views_screen::enter(app, wiring);
        }
        KeyCode::Enter => submit(app, wiring),
        KeyCode::Backspace => {
            app.input.pop();
        }
        KeyCode::Char(typed) if !control => {
            app.notice = None;
            app.input.push(typed);
        }
        _ => {}
    }
}

fn palette_key(app: &mut App, code: KeyCode, control: bool, wiring: &Wiring) {
    let Some((query, chosen)) = app.palette.as_mut() else {
        return;
    };
    match code {
        KeyCode::Esc => app.palette = None,
        KeyCode::Up => *chosen = chosen.saturating_sub(1),
        KeyCode::Down => {
            *chosen = chosen
                .saturating_add(1)
                .min(palette::found(query).len().saturating_sub(1));
        }
        KeyCode::Backspace => {
            query.pop();
            *chosen = 0;
        }
        KeyCode::Enter => run_item(app, wiring),
        KeyCode::Char(typed) if !control => {
            query.push(typed);
            *chosen = 0;
        }
        _ => {}
    }
}

fn run_item(app: &mut App, wiring: &Wiring) {
    let Some((query, chosen)) = app.palette.take() else {
        return;
    };
    let Some(item) = palette::found(&query).get(chosen).copied() else {
        return;
    };
    match item.act {
        palette::Act::Go(agent) => switch(app, agent, wiring),
        palette::Act::Open(panel) => open(app, panel, wiring),
        palette::Act::Slash(words) => {
            words.clone_into(&mut app.input);
            submit(app, wiring);
        }
        palette::Act::Type(words) => {
            app.panel = None;
            words.clone_into(&mut app.input);
        }
        palette::Act::Leave => app.keys = Keys::Leaving,
    }
}

fn after_ctrl_x(app: &mut App, code: KeyCode, wiring: &Wiring) {
    let sidebar = app.keymap.leader_char("sidebar", 'b');
    let agents = app.keymap.leader_char("agents", 'l');
    let models = app.keymap.leader_char("models", 'm');
    match code {
        KeyCode::Char(ch) if ch == sidebar => app.sidebar = !app.sidebar,
        KeyCode::Char(ch) if ch == agents => open(app, Panel::Agents, wiring),
        KeyCode::Char(ch) if ch == models => open(app, Panel::Models, wiring),
        KeyCode::Left if app.panel == Some(Panel::Progress) => close(app, wiring),
        KeyCode::Right | KeyCode::Left => open(app, Panel::Progress, wiring),
        _ => {}
    }
}

fn cycle_effort(app: &mut App, wiring: &Wiring) {
    app.notice = Some("Changing reasoning effort…".to_owned());
    let notes = wiring.notes.clone();
    thread::spawn(move || {
        let outcome = match Kernel::start().and_then(|mut k| k.call("effort.cycle", json!({}))) {
            Ok(Ok(val)) => Ok(format!(
                "Reasoning effort set to {}.",
                val["reasoning_effort"].as_str().unwrap_or("medium")
            )),
            Ok(Err(failure)) => Err(failure.message),
            Err(error) => Err(error.to_string()),
        };
        let _ = notes.send(Note::Done(outcome));
    });
}

fn bg_call(
    app: &mut App,
    wiring: &Wiring,
    pending: &str,
    tool: &'static str,
    args: Value,
    format: fn(&Value) -> String,
) {
    app.notice = Some(pending.to_owned());
    let notes = wiring.notes.clone();
    thread::spawn(move || {
        let outcome = match Kernel::start().and_then(|mut k| k.call(tool, args)) {
            Ok(Ok(val)) => Ok(format(&val)),
            Ok(Err(failure)) => Err(failure.message),
            Err(error) => Err(error.to_string()),
        };
        let _ = notes.send(Note::Done(outcome));
    });
}

fn interrupt(app: &mut App, turn: &Arc<Mutex<Option<Child>>>) {
    let mut running = turn.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(child) = running.as_mut() {
        let _ = child.kill();
        app.notice = Some("Interrupted the Lead's turn.".to_owned());
    } else {
        app.input.clear();
        app.notice = None;
    }
}

fn submit(app: &mut App, wiring: &Wiring) {
    let text = app.input.trim().to_owned();
    if text.is_empty() || app.thinking {
        return;
    }
    app.input.clear();
    if text.starts_with('/') {
        run_slash(app, &text, wiring);
        return;
    }
    app.thinking = true;
    app.notice = None;
    let effects = wake_effects(app);
    let notes = wiring.notes.clone();
    let turn = Arc::clone(&wiring.turn);
    thread::spawn(move || ask_and_wake(&text, &effects, &notes, &turn));
}

fn run_slash(app: &mut App, text: &str, wiring: &Wiring) {
    if run_session_slash(app, text, wiring) {
        return;
    }
    if text == "/exit" || text == "/quit" {
        app.keys = Keys::Leaving;
    } else if text == "/dashboard" {
        dashboard_link(app, wiring);
    } else if text == "/playbook diff" {
        ask_change(app, json!({}), wiring);
    } else if let Some(rest) = text.strip_prefix("/playbook diff ") {
        let parts: Vec<&str> = rest.split_whitespace().collect();
        let args = match parts.as_slice() {
            [miner, from, to] => json!({"miner": miner, "from": from, "to": to}),
            [miner] => json!({"miner": miner}),
            _ => json!({}),
        };
        ask_change(app, args, wiring);
    } else if let Some(rest) = text.strip_prefix("/campaign ") {
        campaign_screen::slash(app, rest.trim(), wiring);
    } else if let Some(asked) = text.strip_prefix("/why") {
        ask_why(app, asked.trim(), wiring);
    } else if let Some(tid) = text.strip_prefix("/threads inspect ") {
        *wiring.asked.lock().unwrap_or_else(PoisonError::into_inner) = json!({"id": tid.trim()});
        open(app, Panel::ThreadInspect, wiring);
    } else if let Some(topic) = text.strip_prefix("/help ") {
        open(app, Panel::Help, wiring);
        app.notice = Some(format!("Help topic: {}", topic.trim()));
    } else if let Some(panel) = Panel::named(text) {
        open(app, panel, wiring);
    } else if let Some(panel) = tables::slash_panel(text) {
        open(app, panel, wiring);
        if !tables::slash(app, text, wiring) {
            app.notice = Some(NOT_YET_SLASH.to_owned());
        }
    } else {
        app.notice = Some(NOT_YET_SLASH.to_owned());
    }
}

fn run_session_slash(app: &mut App, text: &str, wiring: &Wiring) -> bool {
    if text == "/goal" || text.starts_with("/goal ") {
        slash_goal(app, text.strip_prefix("/goal").unwrap_or("").trim(), wiring);
        return true;
    }
    if text == "/autonomous" || text.starts_with("/autonomous ") {
        let rest = text.strip_prefix("/autonomous").unwrap_or("").trim();
        slash_autonomous(app, if rest.is_empty() { "status" } else { rest }, wiring);
        return true;
    }
    if text == "/heartbeat" || text.starts_with("/heartbeat ") {
        slash_heartbeat(app, text.strip_prefix("/heartbeat").unwrap_or("").trim(), wiring);
        return true;
    }
    if text == "/reflect" {
        let miner = if app.agent == Agent::Views { "views" } else { "signals" };
        bg_call(
            app,
            wiring,
            "Queueing fast-loop reflection…",
            "reflect.request",
            json!({"miner": miner}),
            |val| format!("Queued fast-loop reflect for {}.", val["miner"].as_str().unwrap_or("signals")),
        );
        return true;
    }
    if text == "/pause" {
        let miner = if app.agent == Agent::Views { "views" } else { "signals" };
        bg_call(
            app,
            wiring,
            "Pausing miner…",
            "miners.stop",
            json!({"miners": [miner]}),
            |_| "Paused active miner; session remains open.".to_owned(),
        );
        return true;
    }
    if text == "/export" || text.starts_with("/export ") {
        slash_export(app, text.strip_prefix("/export").unwrap_or("").trim(), wiring);
        return true;
    }
    false
}

fn slash_goal(app: &mut App, rest: &str, wiring: &Wiring) {
    let args = if rest == "clear" {
        json!({"clear": true})
    } else if rest.is_empty() {
        json!({})
    } else {
        json!({"text": rest})
    };
    bg_call(app, wiring, "Updating goal…", "goal.update", args, |val| {
        val["goal"]["text"].as_str().map_or_else(
            || "No active goal set.".to_owned(),
            |goal| format!("Goal: {goal}"),
        )
    });
}

fn slash_autonomous(app: &mut App, mode: &str, wiring: &Wiring) {
    bg_call(
        app,
        wiring,
        "Updating autonomous bounds…",
        "autonomous.update",
        json!({"mode": mode}),
        |val| {
            format!(
                "Autonomous: {} (max {} turns, {} min)",
                if val["enabled"].as_bool() == Some(true) { "on" } else { "off" },
                val["max_turns"].as_u64().unwrap_or(20),
                val["max_minutes"].as_u64().unwrap_or(60),
            )
        },
    );
}

fn slash_heartbeat(app: &mut App, rest: &str, wiring: &Wiring) {
    let args = if rest == "now" {
        json!({"now": true})
    } else if let Ok(mins) = rest.parse::<u64>() {
        json!({"minutes": mins})
    } else {
        json!({})
    };
    bg_call(app, wiring, "Reading heartbeat…", "heartbeat.update", args, |val| {
        let mins = val["heartbeat_min"].as_u64().unwrap_or(30);
        if val["triggered"].as_bool() == Some(true) {
            format!("Heartbeat triggered now (cadence {mins} min).")
        } else {
            format!("Heartbeat cadence: every {mins} min.")
        }
    });
}

fn slash_export(app: &mut App, rest: &str, wiring: &Wiring) {
    let parts: Vec<&str> = rest.split_whitespace().collect();
    let default_agent = match app.agent {
        Agent::Lead => "lead",
        Agent::Signals => "signals",
        Agent::Views => "views",
    };
    let (agent_id, out) = match parts.as_slice() {
        [] => (default_agent, None),
        [a] => (*a, None),
        [a, path, ..] => (*a, Some(*path)),
    };
    bg_call(
        app,
        wiring,
        "Exporting local session…",
        "agents.export",
        json!({"agent_id": agent_id, "out": out}),
        |val| {
            format!(
                "Exported {} to {} (local only).",
                val["agent"].as_str().unwrap_or("session"),
                val["path"].as_str().unwrap_or("—"),
            )
        },
    );
}

fn wake_effects(app: &App) -> String {
    let listed: Vec<&str> = app
        .view
        .as_ref()
        .and_then(|view| view["wake_effects"].as_array())
        .map_or_else(Default::default, |effects| effects.iter().filter_map(Value::as_str).collect());
    if listed.is_empty() {
        READ_ONLY.to_owned()
    } else {
        listed.join(",")
    }
}

fn ask_and_wake(text: &str, effects: &str, notes: &Sender<Note>, turn: &Arc<Mutex<Option<Child>>>) {
    let asked = ask(text);
    let failed = asked.is_err();
    let _ = notes.send(Note::Asked(asked));
    if failed {
        return;
    }
    let _ = notes.send(Note::Woke(wake(effects, turn)));
}

fn ask(text: &str) -> Result<(), String> {
    let mut kernel = Kernel::start().map_err(|error| error.to_string())?;
    match kernel.call("lead.ask", json!({"text": text})) {
        Ok(Ok(_)) => Ok(()),
        Ok(Err(failure)) => Err(failure.message),
        Err(error) => Err(error.to_string()),
    }
}

fn wake(effects: &str, turn: &Arc<Mutex<Option<Child>>>) -> Option<i32> {
    if supervisor::ensure().is_err() {
        return None;
    }
    let log = wake_log().ok()?;
    let mut cmd = Command::new(forager_core::fs_util::sibling_exe("forager-supervisor"));
    cmd.args([
        "wake",
        "--agent",
        "lead",
        "--effects",
        effects,
        "--wake",
        LEAD_WAKE,
    ])
    .stdin(Stdio::null())
    .stdout(std::process::Stdio::null())
    .stderr(log);
    forager_core::fs_util::detach_command(&mut cmd);
    let child = cmd.spawn().ok()?;
    *turn.lock().unwrap_or_else(PoisonError::into_inner) = Some(child);
    loop {
        let mut running = turn.lock().unwrap_or_else(PoisonError::into_inner);
        let child = running.as_mut()?;
        if let Ok(Some(status)) = child.try_wait() {
            *running = None;
            return status.code();
        }
        drop(running);
        thread::sleep(TICK);
    }
}

fn wake_log() -> io::Result<std::fs::File> {
    let folder = supervisor::home().join("logs");
    std::fs::create_dir_all(&folder)?;
    std::fs::File::create(folder.join(WAKE_LOG))
}

fn stepped(app: &mut App, outcome: Result<u8, String>, refresh: &Sender<()>) {
    match (app.first_run.as_mut(), outcome) {
        (Some(_), Ok(0)) => {
            app.first_run = None;
            let _ = refresh.send(());
        }
        (Some(run), Ok(step)) => run.at(step),
        (Some(run), Err(reason)) => run.busy = Some(reason),
        (None, _) => {}
    }
}

fn first_key(app: &mut App, code: KeyCode, control: bool, wiring: &Wiring) {
    if control && code == KeyCode::Char('c') {
        app.keys = Keys::Leaving;
        return;
    }
    let Some(run) = app.first_run.as_mut() else {
        return;
    };
    if run.typing {
        typing_key(app, code, wiring);
        return;
    }
    match (run.step, code) {
        (1, _) => terms_key(app, code, wiring),
        (2 | 3, KeyCode::Up) => run.chosen = run.chosen.saturating_sub(1),
        (2, KeyCode::Down) => run.chosen = (run.chosen + 1).min(3),
        (3, KeyCode::Down) => run.chosen = 1,
        (2, KeyCode::Char('s')) => run.at(3),
        (2 | 3, KeyCode::Enter) => choose(app, wiring),
        (4, KeyCode::Enter) => run.at(5),
        (5, KeyCode::Enter) => begin(app, wiring, "Starting your agent…", start_all),
        (step, KeyCode::Esc) if step > 1 => run.at(step - 1),
        _ => {}
    }
}

fn terms_key(app: &mut App, code: KeyCode, wiring: &Wiring) {
    let Some(run) = app.first_run.as_mut() else {
        return;
    };
    match code {
        KeyCode::Down => run.scroll = run.scroll.saturating_add(1),
        KeyCode::Up => run.scroll = run.scroll.saturating_sub(1),
        KeyCode::PageDown | KeyCode::Char(' ') => run.scroll = run.scroll.saturating_add(20),
        KeyCode::PageUp => run.scroll = run.scroll.saturating_sub(20),
        KeyCode::Char('o') => crate::open_url(first_run::TERMS_URL),
        KeyCode::Char('d') => {
            app.farewell = Some(DECLINED.to_owned());
            app.keys = Keys::Leaving;
        }
        KeyCode::Char('a') => accept_terms(app, wiring),
        _ => {}
    }
}

fn accept_terms(app: &mut App, wiring: &Wiring) {
    let Some(version) = app
        .first_view
        .as_ref()
        .and_then(|view| view["terms"]["version"].as_str())
        .map(ToOwned::to_owned)
    else {
        return;
    };
    begin(app, wiring, "Recording that you accepted…", move || {
        tool(
            "terms.accept",
            json!({"version": version, "confirmed": true}),
        )
        .map(|_| 2)
    });
}

fn choose(app: &mut App, wiring: &Wiring) {
    let Some(run) = app.first_run.as_mut() else {
        return;
    };
    let view = app.first_view.as_ref();
    if run.step == 2 {
        let ready =
            view.and_then(|value| value["providers"][run.chosen]["ready"].as_bool()) == Some(true);
        if ready {
            run.at(3);
        } else {
            run.typing = true;
        }
        return;
    }
    if run.chosen == 1 {
        run.typing = true;
        return;
    }
    begin(
        app,
        wiring,
        "Creating your wallet and registering it with OpenForage…",
        || register(None),
    );
}

fn typing_key(app: &mut App, code: KeyCode, wiring: &Wiring) {
    let Some(run) = app.first_run.as_mut() else {
        return;
    };
    match code {
        KeyCode::Esc => {
            run.typing = false;
            run.typed.clear();
        }
        KeyCode::Backspace => {
            run.typed.pop();
        }
        KeyCode::Char(typed) => run.typed.push(typed),
        KeyCode::Enter if !run.typed.is_empty() => typed_enter(app, wiring),
        _ => {}
    }
}

fn typed_enter(app: &mut App, wiring: &Wiring) {
    let Some(run) = app.first_run.as_mut() else {
        return;
    };
    let typed = std::mem::take(&mut run.typed);
    run.typing = false;
    if run.step == 3 {
        begin(
            app,
            wiring,
            "Importing your key and registering it with OpenForage…",
            move || register(Some(&typed)),
        );
        return;
    }
    let provider = app
        .first_view
        .as_ref()
        .and_then(|view| view["providers"][run.chosen]["id"].as_str())
        .unwrap_or_default()
        .to_owned();
    begin(
        app,
        wiring,
        "Checking the key with the provider…",
        move || connect_provider(&provider, &typed).map(|()| 3),
    );
}

fn begin(
    app: &mut App,
    wiring: &Wiring,
    said: &str,
    work: impl FnOnce() -> Result<u8, String> + Send + 'static,
) {
    if let Some(run) = app.first_run.as_mut() {
        run.busy = Some(said.to_owned());
    }
    let notes = wiring.notes.clone();
    thread::spawn(move || {
        let _ = notes.send(Note::Step(work()));
    });
}

pub(crate) fn tool(name: &str, args: Value) -> Result<Value, String> {
    match Kernel::start().and_then(|mut kernel| kernel.call(name, args)) {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(failure)) => Err(failure.message),
        Err(error) => Err(error.to_string()),
    }
}

fn register(key: Option<&str>) -> Result<u8, String> {
    tool("first_run.register", json!({"key": key, "confirmed": true}))?;
    tool("first_run.download", json!({"confirmed": true})).map(|_| 4)
}

fn start_all() -> Result<u8, String> {
    tool(
        "forager.start",
        json!({"miners": ["signals"], "accept_terms": true}),
    )
    .map(|_| 0)
}

fn connect_provider(id: &str, key: &str) -> Result<(), String> {
    let home = supervisor::home();
    let catalog = forager_providers::Catalog::load(&forager_providers::Catalog::cache_path(&home))
        .map_err(|error| error.to_string())?;
    let entry = catalog
        .providers
        .get(id)
        .ok_or_else(|| format!("{id} is not in the provider catalogue"))?;
    forager_providers::verify(entry, key).map_err(|error| error.to_string())?;
    forager_providers::store_key(&home, id, key)
        .map_err(|error| format!("the key could not be stored: {error}"))
}

pub(crate) fn open_url(url: &str) {
    let opener = if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let _ = Command::new(opener)
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}
