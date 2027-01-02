//! With a fake transport and paused time.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};

use parley_core::mcp::McpTool;
use serde_json::json;
use tokio::sync::Notify;

use super::*;
use crate::resources::Completed;
use crate::secrets::testing::Keychain;

/// What the next start gives; without one it works.
#[derive(Default)]
struct World {
    /// A call that takes one is refused once [`Self::refuse`] tells it.
    refusals: Mutex<Vec<()>>,
    refuse: Notify,
    failures: Mutex<VecDeque<Failure>>,
    starts: Mutex<Vec<(ServerId, Instant)>>,
    stops: Mutex<usize>,
    tools: Mutex<Vec<&'static str>>,
    start_time: Mutex<Duration>,
    crash: Notify,
    tools_changed: Notify,
}

#[derive(Clone)]
struct Fake(Arc<World>);

struct FakeLink {
    world: Arc<World>,
    identity: String,
    caller: Arc<FakeCaller>,
}

#[derive(Default)]
struct FakeCaller(AtomicBool, Arc<World>);

#[async_trait::async_trait]
impl Connect for Fake {
    async fn connect(
        &self,
        server: &McpServer,
        output: &Arc<Output>,
    ) -> Result<Box<dyn Link>, Failure> {
        let world = &self.0;
        let start = (server.id.clone(), Instant::now());
        world.starts.lock().unwrap().push(start);
        let start_time = *world.start_time.lock().unwrap();
        tokio::time::sleep(start_time).await;
        output.push("hello".into());
        if let Some(failure) = world.failures.lock().unwrap().pop_front() {
            return Err(failure);
        }
        Ok(Box::new(FakeLink {
            world: world.clone(),
            identity: server.identity(),
            caller: Arc::new(FakeCaller(AtomicBool::default(), world.clone())),
        }))
    }
}

#[async_trait::async_trait]
impl Link for FakeLink {
    fn caller(&self) -> Arc<dyn Call> {
        self.caller.clone()
    }

    async fn tools(&self) -> Result<ToolCache, Failure> {
        let tools = self.world.tools.lock().unwrap();
        Ok(cache(self.identity.clone(), &tools))
    }

    async fn tools_changed(&self) {
        self.world.tools_changed.notified().await;
    }

    async fn ended(&self) {
        self.world.crash.notified().await;
        self.caller.0.store(true, Ordering::Relaxed);
    }

    async fn stop(self: Box<Self>) {
        *self.world.stops.lock().unwrap() += 1;
    }
}

#[async_trait::async_trait]
impl Call for FakeCaller {
    fn is_gone(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }

    async fn call(
        &self,
        server: &str,
        _session: SessionId,
        tool: String,
        _input: Value,
        _limit: Duration,
    ) -> Result<ToolOutput, CallError> {
        let is_refused = self.1.refusals.lock().unwrap().pop().is_some();
        if is_refused {
            self.1.refuse.notified().await;
            return Err(CallError::SignIn(Challenge::default()));
        }
        Ok(ToolOutput::text(format!("{server}: {tool}")))
    }

    fn offers(&self) -> Offers {
        Offers {
            prompts: true,
            ..Offers::default()
        }
    }

    async fn resources(&self, _limit: Duration) -> Result<Arc<Resources>, CallError> {
        Ok(Arc::default())
    }

    async fn prompts(&self, _limit: Duration) -> Result<Arc<Listed<Prompt>>, CallError> {
        Err("broken".into())
    }

    async fn complete(&self, what: Completion, _limit: Duration) -> Result<Vec<String>, CallError> {
        Ok(vec![what.value])
    }

    async fn read(
        &self,
        uri: String,
        _name: &str,
        _limit: Duration,
    ) -> Result<Vec<Result<Item, String>>, CallError> {
        let is_refused = self.1.refusals.lock().unwrap().pop().is_some();
        if is_refused {
            return Err(CallError::SignIn(Challenge::default()));
        }
        Ok(vec![Err(uri)])
    }

    async fn prompt(
        &self,
        _name: String,
        _arguments: Vec<(String, String)>,
        _limit: Duration,
    ) -> Result<Vec<PromptMessage>, CallError> {
        Ok(vec![])
    }
}

fn cache(identity: String, tools: &[&str]) -> ToolCache {
    let tool = |name: &&str| McpTool {
        name: (*name).into(),
        description: String::new(),
        input_schema: json!({"type": "object", "properties": {}}),
        read_only: None,
        destructive: None,
    };
    ToolCache {
        identity,
        tools: tools.iter().map(tool).collect(),
        ..ToolCache::default()
    }
}

fn sign_ins() -> Arc<SignIns> {
    Arc::new(SignIns::new(Arc::new(Keychain::default())))
}

fn setup() -> (Mcp, Arc<World>, mpsc::UnboundedReceiver<Event>) {
    let world = Arc::new(World::default());
    *world.tools.lock().unwrap() = vec!["a", "b"];
    let (mcp, events) = Mcp::with_connector(|_| Fake(world.clone()), sign_ins());
    (mcp, world, events)
}

/// Confirmed already.
fn server(name: &str) -> McpServer {
    let transport = Transport::Stdio {
        command: name.into(),
        args: vec![],
        cwd: None,
        env: vec![],
    };
    let mut server = McpServer::new(name, transport);
    server.id = name.into();
    server.approved_command = Some(server.identity());
    server
}

fn unconfirmed(name: &str) -> McpServer {
    McpServer {
        approved_command: None,
        ..server(name)
    }
}

fn names(mcp: &Mcp, chat: &ToolOverrides) -> Vec<String> {
    let tools = mcp.tools(chat);
    tools.iter().map(|tool| tool.spec.name.clone()).collect()
}

fn origin(mcp: &Mcp, name: &str) -> String {
    let tools = mcp.tools(&chat());
    let tool = tools.iter().find(|tool| tool.spec.name == name);
    tool.map_or_default(|tool| tool.origin.clone())
}

async fn call(mcp: &Mcp, name: &str) -> Result<ToolOutput, String> {
    let origin = origin(mcp, name);
    let result = mcp.call(SessionId::generate(), name, &origin, json!({}));
    let result = result.await;
    result.map_err(|error| error.to_string())
}

fn chat() -> ToolOverrides {
    ToolOverrides::default()
}

impl World {
    fn starts(&self) -> usize {
        self.starts.lock().unwrap().len()
    }

    fn stops(&self) -> usize {
        *self.stops.lock().unwrap()
    }

    fn fail(&self, times: usize, failure: &Failure) {
        let mut failures = self.failures.lock().unwrap();
        failures.extend(std::iter::repeat_n(failure.clone(), times));
    }
}

/// Lets the other tasks run.
async fn settle() {
    tokio::time::sleep(Duration::from_millis(1)).await;
}

#[tokio::test(start_paused = true)]
async fn servers_start_when_their_tools_are_needed() {
    let (mcp, world, _events) = setup();
    let files = server("files");
    mcp.configure(std::slice::from_ref(&files));
    settle().await;
    assert_eq!((world.starts(), names(&mcp, &chat()).len()), (0, 0));

    assert!(mcp.must_prepare(&chat()));
    mcp.prepare(&chat()).await;
    assert!(!mcp.must_prepare(&chat()));
    assert_eq!(names(&mcp, &chat()), ["files__a", "files__b"]);
    assert_eq!(mcp.status(&files.id), ServerStatus::Running);
    let result = call(&mcp, "files__b").await;
    assert_eq!(result, Ok(ToolOutput::text("files: b")));
    assert_eq!(
        call(&mcp, "files__c").await,
        Err("Not run: files__c was changed or removed".into())
    );
    assert_eq!(world.starts(), 1);

    // Known tools are offered without starting it.
    let (mcp, world, _events) = setup();
    mcp.configure(std::slice::from_ref(&files));
    mcp.add_caches([(files.id.clone(), cache(files.identity(), &["a"]))]);
    assert!(!mcp.must_prepare(&chat()));
    assert_eq!(names(&mcp, &chat()), ["files__a"]);
    assert_eq!(world.starts(), 0);
    assert!(call(&mcp, "files__a").await.is_ok());
    assert_eq!(world.starts(), 1);
}

#[tokio::test(start_paused = true)]
async fn only_some_servers_start_with_the_app() {
    let (mcp, world, _events) = setup();
    let at_launch = |server| McpServer {
        start: StartPolicy::AtLaunch,
        ..server
    };
    let disabled = McpServer {
        enabled: false,
        ..at_launch(server("disabled"))
    };
    let servers = [
        server("a"),
        at_launch(server("b")),
        at_launch(unconfirmed("c")),
        disabled,
    ];
    mcp.configure(&servers);
    mcp.launch();
    settle().await;
    let started = world.starts.lock().unwrap().clone();
    assert_eq!(started.len(), 1);
    assert_eq!(started[0].0, "b".into());
    // Nobody is asked at launch.
    assert_eq!(mcp.pending(), []);
}

#[tokio::test(start_paused = true)]
async fn a_crash_loop_ends() {
    let (mcp, world, _events) = setup();
    let files = server("files");
    world.fail(6, &Failure::passing("no luck"));
    mcp.configure(std::slice::from_ref(&files));
    let start = Instant::now();
    mcp.prepare(&chat()).await;
    assert_eq!(
        mcp.status(&files.id),
        ServerStatus::Failed("no luck".into())
    );
    assert_eq!(start.elapsed().as_secs(), 1 + 2 + 4 + 8 + 16);
    assert_eq!(world.starts(), 6);
    assert_eq!(mcp.output(&files.id).len(), 6);
    // The next turn does not wait for it again.
    assert!(!mcp.must_prepare(&chat()));

    // Calls fail at once, and try again later.
    mcp.add_caches([(files.id.clone(), cache(files.identity(), &["a"]))]);
    let error = Err("files does not run: no luck".into());
    assert_eq!(call(&mcp, "files__a").await, error);
    assert_eq!(
        mcp.read(&files.id, "x:".into(), "x").await,
        error.map(|_| vec![])
    );
    assert_eq!(world.starts(), 6);
    // Not if the user asks.
    assert_eq!(mcp.prompts(&files.id).await, Err("files: broken".into()));
    assert_eq!(world.starts(), 7);

    // Restart does not wait.
    let fail = async || {
        world.fail(1, &Failure::permanent("gone"));
        mcp.restart(&files.id).await.unwrap();
        settle().await;
        assert_eq!(mcp.status(&files.id), ServerStatus::Failed("gone".into()));
    };
    fail().await;
    tokio::time::sleep(CALL_RETRY).await;
    assert!(call(&mcp, "files__a").await.is_ok());
    fail().await;
    mcp.restart(&files.id).await.unwrap();
    settle().await;
    assert_eq!(mcp.status(&files.id), ServerStatus::Running);
}

#[tokio::test(start_paused = true)]
async fn old_crashes_are_forgotten() {
    let (mcp, world, _events) = setup();
    let files = server("files");
    mcp.configure(std::slice::from_ref(&files));
    mcp.prepare(&chat()).await;
    for _ in 0..10 {
        world.crash.notify_one();
        settle().await;
        assert_eq!(mcp.status(&files.id), ServerStatus::Starting);
        // A call waits for the restart.
        assert!(call(&mcp, "files__a").await.is_ok());
        tokio::time::sleep(FAILURE_WINDOW / 4).await;
    }
    assert_eq!((world.starts(), world.stops()), (11, 10));
    for _ in 0..6 {
        world.crash.notify_one();
        tokio::time::sleep(Duration::from_secs(20)).await;
    }
    let failed = ServerStatus::Failed("The server stopped unexpectedly".into());
    assert_eq!(mcp.status(&files.id), failed);
}

#[tokio::test(start_paused = true)]
async fn permanent_and_endless_starts() {
    let (mcp, world, _events) = setup();
    let files = server("files");
    world.fail(1, &Failure::permanent("Command not found"));
    mcp.configure(std::slice::from_ref(&files));
    let result = mcp.test(&files.id).await;
    assert_eq!(result, Err("Command not found".into()));
    assert_eq!(world.starts(), 1);

    *world.start_time.lock().unwrap() = Duration::from_secs(9999);
    let start = Instant::now();
    let result = mcp.test(&files.id).await;
    assert_eq!(result, Err("The server did not answer in 60 s".into()));
    assert_eq!(start.elapsed(), START_TIMEOUT);

    mcp.add_caches([(files.id.clone(), cache(files.identity(), &["a"]))]);
    tokio::time::sleep(CALL_RETRY).await;
    let error = call(&mcp, "files__a").await;
    assert_eq!(error, Err("files did not start in 120 s".into()));
}

#[tokio::test(start_paused = true)]
async fn commands_wait_for_the_user() {
    let (mcp, world, _events) = setup();
    let files = unconfirmed("files");
    mcp.configure(std::slice::from_ref(&files));
    let waiting = tokio::spawn({
        let mcp = mcp.clone();
        async move { mcp.prepare(&chat()).await }
    });
    // However long it takes.
    tokio::time::sleep(Duration::from_secs(9999)).await;
    let pending = Pending {
        server: files.clone(),
        in_settings: false,
    };
    assert_eq!(mcp.pending(), [pending]);
    assert_eq!(world.starts(), 0);

    // Not what the dialog shows.
    assert!(!mcp.answer(&files.id, "other", true));
    assert!(mcp.answer(&files.id, &files.identity(), true));
    waiting.await.unwrap();
    assert_eq!(mcp.pending(), []);
    assert_eq!(names(&mcp, &chat()).len(), 2);

    // Another command is asked for again.
    let mut changed = server("files");
    if let Transport::Stdio { args, .. } = &mut changed.transport {
        args.push("-x".into());
    }
    mcp.configure(std::slice::from_ref(&changed));
    assert!(mcp.must_prepare(&chat()));
    let waiting = tokio::spawn({
        let mcp = mcp.clone();
        async move { mcp.prepare(&chat()).await }
    });
    settle().await;
    assert_eq!(mcp.pending().len(), 1);
    assert!(mcp.answer(&files.id, &changed.identity(), false));
    waiting.await.unwrap();
    assert_eq!(world.starts(), 1);
    // Not before every turn.
    assert!(!mcp.must_prepare(&chat()));
}

#[tokio::test(start_paused = true)]
async fn resources_wait_for_the_user_too() {
    let (mcp, world, _events) = setup();
    let files = unconfirmed("files");
    mcp.configure(std::slice::from_ref(&files));
    for run in [false, true] {
        let listing = tokio::spawn({
            let (mcp, id) = (mcp.clone(), files.id.clone());
            async move { mcp.prompts(&id).await }
        });
        settle().await;
        assert_eq!((mcp.pending().len(), world.starts()), (1, 0));
        assert!(mcp.answer(&files.id, &files.identity(), run));
        let expected = if run { "files: broken" } else { NOT_APPROVED };
        assert_eq!(listing.await.unwrap(), Err(expected.into()));
    }
    assert_eq!(world.starts(), 1);
    let servers = mcp.servers(&chat());
    assert!(servers[0].has_prompts && !servers[0].has_resources);
}

#[tokio::test(start_paused = true)]
async fn refused_and_abandoned_questions() {
    let (mcp, world, _events) = setup();
    let files = unconfirmed("files");
    mcp.configure(std::slice::from_ref(&files));
    mcp.add_caches([(files.id.clone(), cache(files.identity(), &["a"]))]);
    let ask = || {
        let mcp = mcp.clone();
        tokio::spawn(async move { call(&mcp, "files__a").await })
    };
    let refused = ask();
    settle().await;
    mcp.answer(&files.id, &files.identity(), false);
    assert_eq!(refused.await.unwrap(), Err(NOT_APPROVED.into()));

    // Stop.
    let stopped = ask();
    settle().await;
    assert_eq!(mcp.pending().len(), 1);
    stopped.abort();
    settle().await;
    assert_eq!(mcp.pending(), []);

    let testing = tokio::spawn({
        let (mcp, id) = (mcp.clone(), files.id.clone());
        async move { mcp.test(&id).await }
    });
    settle().await;
    assert!(mcp.pending()[0].in_settings);
    let removed = ask();
    settle().await;
    // The chat's window may be closed.
    assert!(mcp.pending()[0].in_settings);
    mcp.configure(&[]);
    let error = "The server was removed";
    assert_eq!(removed.await.unwrap(), Err(error.into()));
    assert_eq!(testing.await.unwrap(), Err(error.into()));
    assert_eq!(world.starts(), 0);
}

#[tokio::test(start_paused = true)]
async fn nobody_is_asked_for_a_server_that_is_turned_off() {
    let (mcp, world, _events) = setup();
    let files = unconfirmed("files");
    let off = McpServer {
        enabled: false,
        ..files.clone()
    };
    mcp.configure(std::slice::from_ref(&files));
    mcp.add_caches([(files.id.clone(), cache(files.identity(), &["a"]))]);
    let calling = tokio::spawn({
        let mcp = mcp.clone();
        async move { call(&mcp, "files__a").await }
    });
    let restarting = tokio::spawn({
        let (mcp, id) = (mcp.clone(), files.id.clone());
        async move { mcp.restart(&id).await }
    });
    settle().await;
    assert_eq!(mcp.pending().len(), 1);
    mcp.configure(std::slice::from_ref(&off));
    settle().await;
    assert_eq!(mcp.pending(), []);
    let error = "files is turned off".to_owned();
    assert_eq!(calling.await.unwrap(), Err(error.clone()));
    assert_eq!(restarting.await.unwrap(), Err(error));
    assert_eq!(world.starts(), 0);
}

#[tokio::test(start_paused = true)]
async fn a_changed_server_does_not_get_the_call() {
    let (mcp, world, _events) = setup();
    let files = unconfirmed("files");
    mcp.configure(std::slice::from_ref(&files));
    mcp.add_caches([(files.id.clone(), cache(files.identity(), &["a"]))]);
    let waiting = tokio::spawn({
        let mcp = mcp.clone();
        async move { call(&mcp, "files__a").await }
    });
    settle().await;
    let changed = McpServer {
        transport: server("other").transport,
        ..files.clone()
    };
    mcp.configure(std::slice::from_ref(&changed));
    settle().await;
    assert_eq!(mcp.pending(), []);
    let error = Err("files was changed".into());
    assert_eq!(waiting.await.unwrap(), error);
    assert_eq!(world.starts(), 0);
}

#[tokio::test(start_paused = true)]
async fn changed_servers_stop() {
    let (mcp, world, _events) = setup();
    let files = server("files");
    let running = async || {
        mcp.configure(std::slice::from_ref(&files));
        mcp.restart(&files.id).await.unwrap();
        settle().await;
        assert_eq!(mcp.status(&files.id), ServerStatus::Running);
        world.stops()
    };
    let disabled = McpServer {
        enabled: false,
        ..files.clone()
    };
    let edited = McpServer {
        transport: server("other").transport,
        ..files.clone()
    };
    for servers in [&[disabled][..], &[edited], &[]] {
        let before = running().await;
        mcp.configure(servers);
        settle().await;
        assert_eq!(mcp.status(&files.id), ServerStatus::Stopped);
        assert_eq!(world.stops(), before + 1);
    }

    // What does not matter to the process leaves it alone.
    let before = running().await;
    let renamed = McpServer {
        name: "Documents".into(),
        timeout_s: 5,
        ..files.clone()
    };
    mcp.configure(&[renamed]);
    settle().await;
    assert_eq!(world.stops(), before);
    let result = call(&mcp, "documents__a").await;
    assert_eq!(result, Ok(ToolOutput::text("Documents: a")));

    mcp.shutdown().await;
    assert_eq!(world.stops(), before + 1);
    let error = Err("Parley is quitting".into());
    assert_eq!(call(&mcp, "documents__a").await, error);
}

#[tokio::test(start_paused = true)]
async fn testing_leaves_a_running_server_alone() {
    let (mcp, world, _events) = setup();
    let files = server("files");
    mcp.configure(std::slice::from_ref(&files));
    assert_eq!(mcp.test(&files.id).await.unwrap().tools.len(), 2);
    assert_eq!((world.starts(), world.stops()), (1, 1));
    assert_eq!(mcp.status(&files.id), ServerStatus::Stopped);
    // A call during the test gets its own start.
    *world.start_time.lock().unwrap() = Duration::from_secs(1);
    let (tested, called) = tokio::join!(mcp.test(&files.id), call(&mcp, "files__a"));
    assert!(tested.is_ok() && called.is_ok());
    assert_eq!(mcp.status(&files.id), ServerStatus::Running);
    assert_eq!(world.starts(), 3);
    assert_eq!(mcp.test(&files.id).await.unwrap().tools.len(), 2);
    assert_eq!(world.starts(), 3);
}

#[tokio::test(start_paused = true)]
async fn changed_tools_are_offered() {
    let (mcp, world, mut events) = setup();
    let files = server("files");
    mcp.configure(std::slice::from_ref(&files));
    mcp.prepare(&chat()).await;
    *world.tools.lock().unwrap() = vec!["c"];
    world.tools_changed.notify_one();
    tokio::time::sleep(LIST_PAUSE * 2).await;
    assert_eq!(names(&mcp, &chat()), ["files__c"]);
    let mut lists = vec![];
    while let Ok(event) = events.try_recv() {
        if let Event::Tools(_, cache) = event {
            lists.push(cache.tools.len());
        }
    }
    assert_eq!(lists, [2, 1]);
}

#[test]
fn chats_choose_their_tools() {
    let (mcp, _world, _events) = setup();
    let hidden = McpServer {
        enabled_in_new_chats: false,
        ..server("hidden")
    };
    let mut files = server("files");
    files.enable_tool("b", false);
    let servers = [files.clone(), hidden.clone()];
    mcp.configure(&servers);
    let known = |server: &McpServer| (server.id.clone(), cache(server.identity(), &["a", "b"]));
    mcp.add_caches(servers.iter().map(known));
    assert_eq!(names(&mcp, &chat()), ["files__a"]);

    let mut all = chat();
    all.set_tool(&files, "b", true);
    all.set_server(&hidden, true);
    let expected = ["files__a", "files__b", "hidden__a", "hidden__b"];
    assert_eq!(names(&mcp, &all), expected);
    let mut none = chat();
    none.set_server(&files, false);
    assert_eq!(names(&mcp, &none), [""; 0]);

    // Added later: older chats have it too.
    let later = server("later");
    let servers = [files, hidden, later.clone()];
    mcp.configure(&servers);
    mcp.add_caches([known(&later)]);
    assert_eq!(names(&mcp, &none), ["later__a", "later__b"]);
}

#[test]
fn an_approval_is_for_one_program() {
    let (mcp, _world, mut events) = setup();
    let files = server("files");
    mcp.configure(std::slice::from_ref(&files));
    mcp.add_caches([(files.id.clone(), cache(files.identity(), &["a", "b"]))]);
    let approvals = |mcp: &Mcp| -> Vec<Approval> {
        mcp.tools(&chat())
            .iter()
            .map(|tool| tool.approval)
            .collect()
    };
    assert_eq!(approvals(&mcp), [Approval::Ask; 2]);
    let origin = origin(&mcp, "files__a");
    mcp.set_approval("files__a", "another", Approval::AlwaysAllow);
    assert_eq!(approvals(&mcp), [Approval::Ask; 2]);
    mcp.set_approval("files__a", &origin, Approval::AlwaysAllow);
    assert_eq!(approvals(&mcp), [Approval::AlwaysAllow, Approval::Ask]);
    let saved = std::iter::from_fn(|| events.try_recv().ok()).last();
    let expected = Event::Approval {
        server: files.id.clone(),
        identity: files.identity(),
        tool: "a".into(),
        approval: Approval::AlwaysAllow,
    };
    assert_eq!(saved, Some(expected));

    let mut edited = files;
    edited.set_approval("a", Approval::AlwaysAllow);
    edited.transport = server("other").transport;
    mcp.configure(std::slice::from_ref(&edited));
    // Its tools are not known, as they are another program's.
    assert!(mcp.tools(&chat()).is_empty());
    let other = cache(edited.identity(), &["a"]);
    mcp.0
        .state()
        .caches
        .insert(edited.id.clone(), Arc::new(other));
    mcp.0.state().refresh();
    assert_eq!(approvals(&mcp), [Approval::Ask]);
    assert_ne!(mcp.tools(&chat())[0].origin, origin);
}

#[tokio::test(start_paused = true)]
async fn output_is_told_once_until_read() {
    let (mcp, _world, mut events) = setup();
    let files = server("files");
    mcp.configure(std::slice::from_ref(&files));
    let output = mcp.0.state().entry(&files.id).unwrap().output.clone();
    let mut told = async || {
        tokio::time::sleep(OUTPUT_PAUSE * 2).await;
        let events = std::iter::from_fn(|| events.try_recv().ok());
        events
            .filter(|event| matches!(event, Event::Output(_)))
            .count()
    };
    output.push("1".into());
    output.push("2".into());
    assert_eq!(told().await, 1);
    assert_eq!(mcp.output(&files.id), ["1", "2"]);
    output.push("3".into());
    assert_eq!(told().await, 1);
}

#[tokio::test(start_paused = true)]
async fn reading_asks_for_a_sign_in_too() {
    let (mcp, world, _events) = setup();
    mcp.configure(&[server("x")]);
    let id = ServerId::from("x");
    let wanted = "Sign-in required for x. Sign in to it in Settings.";
    world.refusals.lock().unwrap().push(());
    let refused = mcp.read(&id, "a:b".into(), "b").await;
    assert_eq!(refused.err().unwrap(), wanted);
    // Nobody was asked for these.
    let what = Completion {
        of: Completed::Prompt("p".into()),
        argument: "a".into(),
        value: "v".into(),
        earlier: vec![],
    };
    assert!(mcp.complete(&id, what).await.is_ok());
    assert_eq!(mcp.status(&id), ServerStatus::SignInRequired);
    assert!(mcp.wants_sign_in(&id));
    // Connects again, but to the same server.
    let mut other = server("x");
    other.elicitation = false;
    mcp.configure(&[other]);
    assert!(mcp.wants_sign_in(&id));
    assert!(mcp.read(&id, "a:b".into(), "b").await.is_ok());
    assert_eq!(mcp.status(&id), ServerStatus::Running);

    // Also if it does not start.
    mcp.stop(&id);
    let failure = Failure {
        challenge: Some(Challenge::default()),
        ..Failure::permanent("x")
    };
    world.failures.lock().unwrap().push_back(failure);
    assert_eq!(mcp.prompts(&id).await.err().unwrap(), wanted);
}

#[tokio::test(start_paused = true)]
async fn a_refusal_counts_only_for_the_current_connection() {
    let (mcp, world, _events) = setup();
    mcp.configure(&[server("x")]);
    mcp.prepare(&chat()).await;
    let name = names(&mcp, &chat())[0].clone();
    let refuse = || world.refusals.lock().unwrap().push(());

    refuse();
    let called = call(&mcp, &name);
    let restarted = async {
        while !world.refusals.lock().unwrap().is_empty() {
            tokio::task::yield_now().await;
        }
        mcp.restart(&"x".into()).await.unwrap();
        world.refuse.notify_one();
    };
    let (called, ()) = tokio::join!(called, restarted);
    assert_eq!(called, Ok(ToolOutput::text("x: a")));
    assert_eq!(mcp.status(&"x".into()), ServerStatus::Running);

    refuse();
    world.refuse.notify_one();
    let refused = call(&mcp, &name).await;
    assert_eq!(refused, Err("Sign-in required for x".into()));
    assert_eq!(mcp.status(&"x".into()), ServerStatus::SignInRequired);
}
