//! Leads someone through a task: listens, looks, points, and looks again after each click.
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};

use crate::hotkey::{self, Key};
use crate::icons::Icons;
use crate::model::{Answer, Pick, Picker};
use crate::models::{self, LANGUAGE, Progress, SPEECH};
use crate::overlay::{Clicks, Overlay, tick};
use crate::scan::{detector, scan};
use crate::snapshot::Snapshot;
use crate::ui::{Action, Permission, State, Ui, invitation};
use crate::voice::{Recorder, SpeechToText};
use crate::{Rect, Target, ax, capture};

// Long enough to tell a hold from a shortcut like Command-C.
const HOLD: Duration = Duration::from_millis(150);
/// How long an app gets to react to a click before the next look.
const SETTLE: Duration = Duration::from_millis(500);
const MENU_OPENS: Duration = Duration::from_millis(1500);
const NOTE: Duration = Duration::from_secs(4);
const ARROW: Duration = Duration::from_secs(60);
const MOST_STEPS: usize = 8;
/// Clicks this close to the target still count.
const NEAR: f64 = 4.0;

/// What to have on screen.
#[derive(Debug)]
enum Show {
    Nothing,
    /// The models are loaded.
    Ready,
    Listening,
    /// They stopped talking.
    Thinking,
    /// The question, as it was understood.
    Heard(String),
    /// An answer in words, under the question.
    Reply(String),
    /// Progress between steps. Stays until something replaces it.
    Status(String),
    /// Goes away by itself.
    Note(String),
    Arrow(Rect, String),
    /// Nothing will work until this is sorted out.
    Broken(String),
    Quit,
}

enum Event {
    /// Someone started talking, so read the screen meanwhile.
    Look,
    Speech(Vec<f32>),
    Question(String),
    Clicked,
    /// They clicked elsewhere, pressed Escape or let the arrow time out.
    Stop,
}

/// Runs the app: answers questions until someone quits it.
pub fn listen(app: Option<String>) -> Result<()> {
    run(app, None)
}

/// Leads through one typed question, then returns.
pub fn ask(app: Option<String>, question: String) -> Result<()> {
    run(app, Some(question))
}

fn run(app: Option<String>, question: Option<String>) -> Result<()> {
    let main = capture::connect()?;
    let mut ui = Ui::new(main)?;
    let (shows, screen) = channel();
    let (events, inbox) = channel();
    let paused = Arc::new(AtomicBool::new(false));

    let (keys, key_events) = channel();
    let show = shows.clone();
    thread::spawn(move || {
        while !ax::allowed() {
            thread::sleep(Duration::from_secs(1));
        }
        let report = move |key| {
            let _ = keys.send(key);
        };
        if let Err(error) = hotkey::watch(report) {
            let _ = show.send(Show::Note(format!("Keyboard: {error}")));
        }
    });
    let once = question.is_some();
    let (show, event, quiet) = (shows.clone(), events.clone(), paused.clone());
    thread::spawn(move || {
        record(key_events, || !once && models::installed() && !quiet.load(Ordering::Relaxed), event, show)
    });

    if let Some(question) = question {
        events.send(Event::Question(question))?;
    } else if Permission::all_allowed() && models::installed() {
        ui.open("Getting ready…");
    } else {
        ui.open_setup()?;
    }
    let brain = thread::spawn(move || {
        let result = Guide::load(app, once, inbox, shows.clone()).and_then(Guide::run);
        let _ = shows.send(match &result {
            Err(error) if !once => Show::Broken(format!("{error:#}")),
            _ => Show::Quit,
        });
        result
    });
    let quit = Display::new(ui, events, paused).run(screen)?;
    // Someone quitting shouldn't have to wait for an answer nobody will see.
    if quit { Ok(()) } else { brain.join().map_err(|_| anyhow::anyhow!("the guide crashed"))? }
}

/// Everything visible. Lives on the main thread.
struct Display {
    ui: Ui,
    events: Sender<Event>,
    paused: Arc<AtomicBool>,
    clicks: Clicks,
    overlay: Option<Overlay>,
    target: Option<Rect>,
    /// When the overlay or the ask box goes away by itself.
    until: Option<Instant>,
    question: String,
    /// What the icon says while nothing is going on.
    rest: State,
}

impl Display {
    fn new(ui: Ui, events: Sender<Event>, paused: Arc<AtomicBool>) -> Self {
        Self {
            ui,
            events,
            paused,
            clicks: Clicks::new(),
            overlay: None,
            target: None,
            until: None,
            question: String::new(),
            rest: State::Loading,
        }
    }

    /// Returns true if someone chose to quit.
    fn run(mut self, screen: Receiver<Show>) -> Result<bool> {
        loop {
            tick();
            while let Some(action) = self.ui.next() {
                if self.act(action)? {
                    return Ok(true);
                }
            }
            let click = self.clicks.next();
            if let (Some(rect), Some(at)) = (self.target, click) {
                self.clear();
                let near = Rect::new(rect.x - NEAR, rect.y - NEAR, rect.w + 2.0 * NEAR, rect.h + 2.0 * NEAR);
                self.send(if near.contains(at) { Event::Clicked } else { Event::Stop });
            }
            if self.until.is_some_and(|until| Instant::now() > until) {
                if self.target.is_some() {
                    self.send(Event::Stop);
                }
                self.clear();
                self.ui.close();
            }
            while let Ok(show) = screen.try_recv() {
                if matches!(show, Show::Quit) {
                    return Ok(false);
                }
                self.show(show);
            }
        }
    }

    fn act(&mut self, action: Action) -> Result<bool> {
        match action {
            Action::Ask if !models::installed() => self.ui.open_setup()?,
            Action::Ask => {
                self.clear();
                self.ui.open(&if self.rest == State::Loading { "Getting ready…".into() } else { invitation() });
                // Reads the screen while they type.
                self.send(Event::Look);
            }
            Action::Submit => {
                if let Some(question) = self.ui.submit() {
                    self.ui.state(State::Thinking);
                    self.send(Event::Question(question));
                }
            }
            Action::Pause => {
                let paused = !self.paused.fetch_xor(true, Ordering::Relaxed);
                self.clear();
                self.ui.close();
                self.send(Event::Stop);
                self.ui.state(if paused { State::Paused } else { self.rest });
            }
            Action::Permissions => {
                self.clear();
                self.send(Event::Stop);
                self.ui.open_setup()?;
            }
            Action::Allow(permission) => permission.request(),
            Action::Download => models::download(),
            Action::Reopen => {
                reopen()?;
                return Ok(true);
            }
            Action::Quit => return Ok(true),
        }
        Ok(false)
    }

    fn show(&mut self, show: Show) {
        // Typing isn't interrupted by the end of something else.
        if self.ui.typing() && matches!(show, Show::Nothing | Show::Note(_) | Show::Ready) {
            if matches!(show, Show::Ready) {
                self.rest = State::Ready;
                self.ui.hint(&invitation());
                self.ui.state(self.resting());
                return;
            }
            if let Show::Note(text) = &show {
                self.ui.hint(text);
                return;
            }
        }
        // The old one goes first, so two are never up together.
        self.clear();
        let mut state = self.resting();
        let drawn = match show {
            Show::Ready => {
                self.rest = State::Ready;
                state = self.resting();
                None
            }
            Show::Nothing | Show::Quit => {
                self.ui.close();
                None
            }
            Show::Listening => {
                state = State::Listening;
                self.ui.tell("", "Listening…");
                None
            }
            Show::Thinking => {
                state = State::Thinking;
                self.ui.hint("Thinking…");
                None
            }
            Show::Heard(question) => {
                state = State::Thinking;
                self.ui.tell(&question, "Looking…");
                self.question = question;
                None
            }
            Show::Reply(text) => {
                self.until = Some(Instant::now() + NOTE);
                self.ui.tell(&self.question, &text);
                None
            }
            Show::Broken(text) => {
                self.rest = State::Broken;
                state = State::Broken;
                eprintln!("error: {text}");
                self.ui.tell("Wherezit can't start", &text);
                None
            }
            Show::Status(text) => {
                state = State::Thinking;
                Some(Overlay::message(&text))
            }
            Show::Note(text) => {
                self.until = Some(Instant::now() + NOTE);
                self.ui.close();
                Some(Overlay::message(&text))
            }
            Show::Arrow(rect, caption) => {
                let (x, y) = rect.center();
                println!("arrow at {x:.0},{y:.0}  {caption}");
                (self.target, self.until) = (Some(rect), Some(Instant::now() + ARROW));
                self.ui.close();
                Some(Overlay::arrow(&rect, &caption))
            }
        };
        self.ui.state(state);
        match drawn {
            None => {}
            Some(Ok(drawn)) => self.overlay = Some(drawn),
            Some(Err(error)) => {
                eprintln!("could not draw: {error:#}");
                if self.target.take().is_some() {
                    self.send(Event::Stop);
                }
            }
        }
    }

    fn resting(&self) -> State {
        if self.paused.load(Ordering::Relaxed) { State::Paused } else { self.rest }
    }

    fn clear(&mut self) {
        (self.overlay, self.target, self.until) = (None, None, None);
    }

    fn send(&self, event: Event) {
        let _ = self.events.send(event);
    }
}

/// Starts the app again once this copy is gone. Some permissions only count after that.
fn reopen() -> Result<()> {
    let program = std::env::current_exe()?;
    let bundle = program.ancestors().find(|p| p.extension().is_some_and(|e| e == "app"));
    let bundle = bundle.context("only the Mac app can reopen itself")?;
    std::process::Command::new("/bin/sh")
        .args(["-c", "sleep 1; exec /usr/bin/open \"$0\""])
        .arg(bundle)
        .spawn()?;
    Ok(())
}

/// Turns the held key into a recording, when `listening` says so. Escape always counts.
fn record(
    keys: Receiver<Key>,
    listening: impl Fn() -> bool,
    events: Sender<Event>,
    shows: Sender<Show>,
) {
    let mut recorder: Option<Recorder> = None;
    while let Ok(key) = keys.recv() {
        match key {
            Key::Pressed if listening() => {
                match keys.recv_timeout(HOLD) {
                    Err(RecvTimeoutError::Timeout) => {}
                    _ => continue,
                }
                match Recorder::start() {
                    Ok(started) => {
                        recorder = Some(started);
                        let _ = shows.send(Show::Listening);
                        let _ = events.send(Event::Look);
                    }
                    Err(error) => {
                        let _ = shows.send(Show::Note(format!("Microphone: {error}")));
                    }
                }
            }
            Key::Released => {
                if let Some(recorder) = recorder.take() {
                    let _ = shows.send(Show::Thinking);
                    let _ = events.send(Event::Speech(recorder.stop()));
                }
            }
            Key::Cancelled if recorder.is_none() => {}
            Key::Cancelled | Key::Escape => {
                recorder = None;
                let _ = shows.send(Show::Nothing);
                let _ = events.send(Event::Stop);
            }
            Key::Pressed => {}
        }
    }
}

struct Guide {
    app: Option<String>,
    once: bool,
    inbox: Receiver<Event>,
    shows: Sender<Show>,
    waiting: Option<Event>,
    detector: Option<Icons>,
    picker: Picker,
    speech: Option<SpeechToText>,
    /// The screen the model has read but not answered about yet.
    seen: Option<Snapshot>,
    task: Option<Task>,
}

struct Task {
    question: String,
    clicked: Vec<String>,
    aim: Option<Aim>,
}

/// What the arrow is on.
struct Aim {
    label: String,
    /// The item to point at once this menu is open.
    then: Option<Inside>,
}

struct Inside {
    pid: i32,
    menu: String,
    item: String,
}

impl Guide {
    /// Waits for the models if they aren't here yet.
    fn load(app: Option<String>, once: bool, inbox: Receiver<Event>, shows: Sender<Show>) -> Result<Self> {
        if once {
            let _ = shows.send(Show::Status("Loading…".into()));
        }
        ensure!(!once || models::installed(), "the models are missing: open the app to download them");
        while models::progress() != Progress::Installed {
            thread::sleep(Duration::from_millis(500));
        }
        let speech = if once { None } else { Some(SpeechToText::load(&SPEECH.path())?) };
        let picker = Picker::load(&LANGUAGE.path(), None)?;
        let detector = detector();
        if !once {
            println!("ready: hold {} and ask, Escape hides the arrow", hotkey::NAME);
            let _ = shows.send(Show::Ready);
        }
        Ok(Self { app, once, inbox, shows, waiting: None, detector, picker, speech, seen: None, task: None })
    }

    fn run(mut self) -> Result<()> {
        loop {
            let event = match self.waiting.take() {
                Some(event) => event,
                None => match self.inbox.recv() {
                    Ok(event) => event,
                    Err(_) => return Ok(()),
                },
            };
            if let Err(error) = self.handle(event) {
                self.task = None;
                eprintln!("error: {error:#}");
                self.show(Show::Note(format!("{error}")));
            }
            if self.once && self.task.is_none() {
                // Leaves time to read the last message.
                thread::sleep(NOTE);
                return Ok(());
            }
        }
    }

    fn handle(&mut self, event: Event) -> Result<()> {
        match event {
            Event::Look => {
                self.task = None;
                // If this fails, the question tries again and says why.
                if let Err(error) = self.look() {
                    println!("could not look yet: {error:#}");
                }
                Ok(())
            }
            Event::Speech(audio) => {
                let start = Instant::now();
                let speech = self.speech.as_mut().context("the speech model is not loaded")?;
                let Some(question) = speech.hear(&audio)? else {
                    self.show(Show::Note(format!("I didn't hear a question. Hold {} while you talk", hotkey::NAME)));
                    return Ok(());
                };
                println!("speech           {:>5} ms  {question:?}", start.elapsed().as_millis());
                self.begin(question)
            }
            Event::Question(question) => self.begin(question),
            Event::Clicked => self.clicked(),
            Event::Stop => {
                self.task = None;
                Ok(())
            }
        }
    }

    fn begin(&mut self, question: String) -> Result<()> {
        self.show(Show::Heard(question.clone()));
        self.task = Some(Task { question, clicked: Vec::new(), aim: None });
        self.answer()
    }

    /// Reads the screen, ready for a question.
    fn look(&mut self) -> Result<()> {
        self.seen = None;
        let snapshot = scan(self.app.as_deref(), self.detector.as_ref())?;
        let start = Instant::now();
        self.picker.prepare(&snapshot)?;
        println!("screen read      {:>5} ms", start.elapsed().as_millis());
        self.seen = Some(snapshot);
        Ok(())
    }

    /// Works out the next thing to click and points at it.
    fn answer(&mut self) -> Result<()> {
        if self.seen.is_none() {
            self.look()?;
        }
        let snapshot = self.seen.take().context("nothing was seen")?;
        let Some(task) = &mut self.task else { return Ok(()) };
        let start = Instant::now();
        let answer = self.picker.ask(&task.question, &task.clicked)?;
        println!("answer           {:>5} ms  {}", start.elapsed().as_millis(), answer.label);

        // Something happened meanwhile, such as Escape or a new question.
        self.waiting = self.inbox.try_recv().ok();
        if self.waiting.is_some() {
            return Ok(());
        }
        let first = task.clicked.is_empty();
        match step(&snapshot, &answer, &task.clicked) {
            Step::Point(rect, caption, then) => {
                task.aim = Some(Aim { label: answer.label, then });
                self.show(Show::Arrow(rect, caption));
            }
            Step::Finish(text) => {
                self.task = None;
                self.show(if first { Show::Reply(text) } else { Show::Note(text) });
            }
        }
        Ok(())
    }

    fn clicked(&mut self) -> Result<()> {
        let Some(task) = &mut self.task else { return Ok(()) };
        let Some(aim) = task.aim.take() else { return Ok(()) };
        if let Some(Inside { pid, menu, item }) = aim.then {
            // The menu's contents are known, so the model isn't needed.
            let start = Instant::now();
            while start.elapsed() < MENU_OPENS {
                if let Some(rect) = ax::open_item(pid, &menu, &item) {
                    println!("menu opened      {:>5} ms  {item}", start.elapsed().as_millis());
                    task.aim = Some(Aim { label: aim.label, then: None });
                    self.show(Show::Arrow(rect, format!("Choose {item}")));
                    return Ok(());
                }
                thread::sleep(Duration::from_millis(40));
            }
            task.clicked.push(format!("{menu} menu"));
        } else {
            task.clicked.push(aim.label);
        }
        self.show(Show::Status("Looking for the next step…".into()));
        thread::sleep(SETTLE);
        // Menus fade out after a click, unless it opened another one.
        let start = Instant::now();
        while capture::menu_open() && start.elapsed() < SETTLE {
            thread::sleep(Duration::from_millis(40));
        }
        self.look()?;
        self.answer()
    }

    fn show(&self, show: Show) {
        let _ = self.shows.send(show);
    }
}

enum Step {
    Point(Rect, String, Option<Inside>),
    Finish(String),
}

/// Turns the model's answer into an arrow, or an end.
fn step(snapshot: &Snapshot, answer: &Answer, clicked: &[String]) -> Step {
    let done = || Step::Finish("That's it".into());
    let lost = || Step::Finish("I can't find that on this screen".into());
    // Going back to something already clicked means there is nothing new to do.
    if clicked.len() >= MOST_STEPS || clicked.contains(&answer.label) {
        return done();
    }
    match &answer.pick {
        Pick::Done => done(),
        Pick::Nothing if clicked.is_empty() => lost(),
        Pick::Nothing => done(),
        Pick::Target(id) => match snapshot.targets.iter().find(|t| t.id == *id) {
            Some(target) => Step::Point(target.rect, caption(target), None),
            None => lost(),
        },
        Pick::Item { menu, item } => {
            match snapshot.targets.iter().find(|t| t.role == "menubaritem" && t.name == *menu) {
                Some(target) => {
                    let inside = Inside {
                        pid: snapshot.pid,
                        menu: menu.clone(),
                        item: item.clone(),
                    };
                    Step::Point(target.rect, format!("Open the {menu} menu"), Some(inside))
                }
                None => lost(),
            }
        }
    }
}

fn caption(target: &Target) -> String {
    let name = target.name.trim();
    // Tooltips often end with a shortcut in brackets.
    let name = match name.split_once(" (") {
        Some((start, _)) if !start.is_empty() => start,
        _ => name,
    };
    match target.role.as_str() {
        "textfield" | "textarea" | "searchfield" | "combobox" => format!("Type in {name}"),
        "menubaritem" => format!("Open the {name} menu"),
        "menuitem" => format!("Choose {name}"),
        ax::DOCK => format!("Open {name}"),
        _ => format!("Click {name}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Source;

    fn answer(pick: Pick, label: &str) -> Answer {
        Answer { pick, label: label.into() }
    }

    fn screen() -> Snapshot {
        let mut file = Target::new(Rect::new(10., 0., 40., 24.), "File", "menubaritem", Source::Accessibility);
        file.id = 1;
        Snapshot {
            app: "Test".into(),
            region: Rect::default(),
            scale: 1.0,
            targets: vec![file],
            menus: Vec::new(),
            pid: 1,
            image: Default::default(),
        }
    }

    #[test]
    fn a_menu_item_starts_at_its_menu() {
        let pick = Pick::Item { menu: "File".into(), item: "New Folder".into() };
        let Step::Point(rect, caption, Some(inside)) =
            step(&screen(), &answer(pick, "File menu > New Folder"), &[])
        else {
            panic!("no arrow")
        };
        assert_eq!((rect.x, caption.as_str()), (10., "Open the File menu"));
        assert_eq!(inside.item, "New Folder");
    }

    #[test]
    fn captions_fit_what_is_pointed_at() {
        let say = |name: &str, role: &str| {
            caption(&Target::new(Rect::default(), name, role, Source::Accessibility))
        };
        assert_eq!(say("Split Editor Right (⌘) [⌥] Split Down", "button"), "Click Split Editor Right");
        assert_eq!(say("Search", "searchfield"), "Type in Search");
        assert_eq!(say("File", "menubaritem"), "Open the File menu");
    }

    #[test]
    fn it_ends_instead_of_going_in_circles() {
        let ends = |pick, label: &str, clicked: &[String]| {
            matches!(step(&screen(), &answer(pick, label), clicked), Step::Finish(_))
        };
        let clicked = ["File menu".to_string()];
        assert!(!ends(Pick::Target(1), "File menu", &[]));
        assert!(ends(Pick::Target(1), "File menu", &clicked));
        assert!(ends(Pick::Done, "done", &clicked));
        assert!(ends(Pick::Nothing, "nothing", &[]));
        assert!(ends(Pick::Target(1), "Other", &vec!["x".to_string(); MOST_STEPS]));
    }
}
