//! What happens between the steps of a turn: the calls of a step run one after
//! the other, each only if the user allows it, and their results go back to the
//! model.

use std::collections::VecDeque;
use std::sync::Arc;

use serde_json::Value;

use crate::domain::{
    Message, MessagePart, ResourceRef, ResultContent, Role, ToolInput, ToolOutcome,
};
use crate::tools::{Approval, ToolDef, ToolSpec};

/// A call to run.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub input: Value,
    /// Who runs it ([`ToolDef::origin`]), once that is known.
    pub origin: String,
}

/// What the user says to a call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    AllowOnce,
    /// Also later calls of the tool; the caller tells the registry.
    AlwaysAllow,
    Deny,
}

/// What to do next.
#[derive(Debug, Clone, PartialEq)]
pub enum Next {
    /// Ask the user, then [`ToolLoop::decide`].
    Ask,
    /// Then [`ToolLoop::ran`].
    Run(ToolCall),
    /// Send the results to the model.
    Step,
    /// The turn is over.
    End,
}

#[derive(Debug, PartialEq)]
pub struct Progress {
    /// New [`MessagePart::ToolResult`]s, in the order of the calls.
    pub results: Vec<MessagePart>,
    pub next: Next,
}

/// The tool calls of one turn.
#[derive(Debug)]
pub struct ToolLoop {
    /// What the model was told in this step.
    offered: Arc<[ToolSpec]>,
    /// How many calls may still come. Every call counts, so that a model that
    /// only makes mistakes does not go on forever.
    left: u32,
    /// Of the step, without those that have a result.
    calls: VecDeque<(ToolCall, Option<String>)>,
    /// Of the first of them.
    state: CallState,
    /// What the running one asked the user for.
    inputs: Vec<ToolInput>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CallState {
    /// Waits for the user.
    Asking,
    Running {
        /// The user has signed in this often for the call.
        sign_ins: u32,
    },
    /// Its server refused it: waits until the user has signed in.
    Held { sign_ins: u32 },
}

/// A call that is still refused then ends.
const MAX_SIGN_INS: u32 = 2;

impl ToolLoop {
    pub fn new(limit: u32) -> Self {
        Self {
            offered: Arc::default(),
            left: limit,
            calls: VecDeque::new(),
            state: CallState::Asking,
            inputs: vec![],
        }
    }

    /// The model is asked, and told of these tools.
    pub fn step_started(&mut self, offered: Arc<[ToolSpec]>) {
        self.offered = offered;
    }

    /// The call that waits for the user.
    pub fn asking(&self) -> Option<&ToolCall> {
        self.first(self.state == CallState::Asking)
    }

    pub fn running(&self) -> Option<&ToolCall> {
        self.first(matches!(self.state, CallState::Running { .. }))
    }

    /// The call that waits for a sign-in.
    pub fn held(&self) -> Option<&ToolCall> {
        self.first(matches!(self.state, CallState::Held { .. }))
    }

    /// The running call asked for this; it is kept with the result. `false`: it is not new.
    pub fn asked(&mut self, input: ToolInput) -> bool {
        // What costs nothing is told once, however often the server repeats it.
        let is_new = self.running().is_some()
            && (matches!(input, ToolInput::Sampling { .. }) || !self.inputs.contains(&input));
        if is_new {
            self.inputs.push(input);
        }
        is_new
    }

    /// Of the running or held call.
    pub fn inputs(&self) -> &[ToolInput] {
        &self.inputs
    }

    fn first(&self, is_in_state: bool) -> Option<&ToolCall> {
        let (call, _) = self.calls.front()?;
        is_in_state.then_some(call)
    }

    /// The model's message is complete. `tools` has those of the registry now: the
    /// user may have changed their mind about one. `None` if nothing was called.
    pub fn step_ended(&mut self, reply: &Message, tools: &[ToolDef]) -> Option<Progress> {
        self.calls = calls(reply).collect();
        (!self.calls.is_empty()).then(|| self.advance(vec![], tools))
    }

    /// `None` if this is not the call that waits.
    pub fn decide(&mut self, id: &str, decision: Decision, tools: &[ToolDef]) -> Option<Progress> {
        let call = self.asking().filter(|call| call.id == id)?;
        if decision == Decision::Deny {
            let denied = failed(
                &call.id,
                "The user denied this tool call.",
                ToolOutcome::Denied,
            );
            return Some(self.answered(denied, tools));
        }
        Some(self.run(0, tools))
    }

    /// Runs the first call, if it still is the one the user saw: while its card was
    /// waiting, the tool may have gone or been replaced.
    fn run(&mut self, sign_ins: u32, tools: &[ToolDef]) -> Progress {
        let Some((call, _)) = self.calls.front() else {
            return self.advance(vec![], tools);
        };
        let refused = match tools.iter().find(|tool| tool.spec.name == call.name) {
            None => Some(UNKNOWN),
            Some(tool) if tool.origin != call.origin => Some(REPLACED),
            Some(_) => None,
        };
        if let Some(reason) = refused {
            let refused = failed(&call.id, reason, ToolOutcome::NotRun);
            return self.answered(refused, tools);
        }
        let next = Next::Run(call.clone());
        self.state = CallState::Running { sign_ins };
        Progress {
            results: vec![],
            next,
        }
    }

    /// The running call was refused until the user signs in. False if it is not the
    /// one that runs, or if signing in did not help.
    pub fn hold(&mut self, id: &str) -> bool {
        let CallState::Running { sign_ins } = self.state else {
            return false;
        };
        let can_hold = sign_ins < MAX_SIGN_INS && self.running().is_some_and(|call| call.id == id);
        if can_hold {
            self.state = CallState::Held { sign_ins };
        }
        can_hold
    }

    /// The user has signed in: the call that waits for it runs again.
    pub fn signed_in(&mut self, tools: &[ToolDef]) -> Option<Progress> {
        let CallState::Held { sign_ins } = self.state else {
            return None;
        };
        Some(self.run(sign_ins + 1, tools))
    }

    /// The running or held call did not run, for this reason. `None` if it is
    /// another one.
    pub fn refused(&mut self, id: &str, reason: &str, tools: &[ToolDef]) -> Option<Progress> {
        let call = self.running().or_else(|| self.held());
        call.filter(|call| call.id == id)?;
        Some(self.answered(failed(id, reason, ToolOutcome::NotRun), tools))
    }

    /// The running call gave this. `None` if it is not the one that runs.
    pub fn ran(
        &mut self,
        id: &str,
        content: Vec<ResultContent>,
        resources: Vec<ResourceRef>,
        is_error: bool,
        tools: &[ToolDef],
    ) -> Option<Progress> {
        self.running().filter(|call| call.id == id)?;
        let result = MessagePart::ToolResult {
            tool_use_id: id.to_owned(),
            content,
            is_error,
            outcome: if is_error {
                ToolOutcome::Error
            } else {
                ToolOutcome::Ok
            },
            inputs: vec![],
            resources,
        };
        Some(self.answered(result, tools))
    }

    /// The first call has this result.
    fn answered(&mut self, mut result: MessagePart, tools: &[ToolDef]) -> Progress {
        self.move_inputs(&mut result);
        self.calls.pop_front();
        self.advance(vec![result], tools)
    }

    /// Also if the call did not run to its end: a reply of a model was paid for.
    fn move_inputs(&mut self, result: &mut MessagePart) {
        if let MessagePart::ToolResult { inputs, .. } = result {
            *inputs = std::mem::take(&mut self.inputs);
        }
    }

    fn advance(&mut self, mut results: Vec<MessagePart>, tools: &[ToolDef]) -> Progress {
        while let Some((call, invalid)) = self.calls.front_mut() {
            let id = &call.id;
            if self.left == 0 {
                results.extend(self.drain(
                    "Not run: tool call limit reached",
                    ToolOutcome::LimitReached,
                ));
                return Progress {
                    results,
                    next: Next::End,
                };
            }
            self.left -= 1;
            let tool = tools.iter().find(|tool| tool.spec.name == call.name);
            let refused = if let Some(raw) = invalid {
                Some(invalid_arguments(raw))
            } else if tool.is_none() || !self.offered.iter().any(|spec| spec.name == call.name) {
                Some(UNKNOWN.to_owned())
            } else {
                None
            };
            if let Some(reason) = refused {
                results.push(failed(id, &reason, ToolOutcome::NotRun));
                self.calls.pop_front();
                continue;
            }
            let is_allowed = tool.is_some_and(|tool| tool.approval == Approval::AlwaysAllow);
            call.origin = tool.map_or_default(|tool| tool.origin.clone());
            let next = if is_allowed {
                self.state = CallState::Running { sign_ins: 0 };
                Next::Run(call.clone())
            } else {
                self.state = CallState::Asking;
                Next::Ask
            };
            return Progress { results, next };
        }
        Progress {
            results,
            next: Next::Step,
        }
    }

    /// Ends the turn: results for the calls that have none.
    pub fn stop(&mut self) -> Vec<MessagePart> {
        let running = self.running().map(|call| (call, STOPPED_RUNNING));
        let begun = running.or_else(|| Some((self.held()?, STOPPED)));
        let mut begun = begun.map(|(call, text)| failed(&call.id, text, ToolOutcome::Stopped));
        if let Some(result) = &mut begun {
            self.move_inputs(result);
            self.calls.pop_front();
        }
        let waiting = self.drain(STOPPED, ToolOutcome::Stopped);
        begun.into_iter().chain(waiting).collect()
    }

    fn drain(&mut self, reason: &str, outcome: ToolOutcome) -> Vec<MessagePart> {
        let calls = self.calls.drain(..);
        calls
            .map(|(call, _)| failed(&call.id, reason, outcome))
            .collect()
    }
}

const STOPPED: &str = "Stopped by the user";
const STOPPED_RUNNING: &str =
    "Stopped by the user while the tool was running. It may have taken effect.";
const UNKNOWN: &str = "Unknown tool";
const REPLACED: &str = "Not run: the tool was replaced by another one of the same name";

/// Results for a reply that was stopped before its calls could run.
pub fn stopped_results(reply: &Message) -> Vec<MessagePart> {
    let calls = reply.tool_calls();
    calls
        .map(|call| failed(call.id, STOPPED, ToolOutcome::Stopped))
        .collect()
}

/// Whether the turn at the end can go on where it ended: its results were not sent,
/// and the user did not stop it.
pub fn can_continue<'a>(mut messages: impl DoubleEndedIterator<Item = &'a Message>) -> bool {
    let last = messages.next_back().filter(|m| m.role == Role::Tool);
    last.is_some_and(|last| {
        !last.parts.iter().any(|part| {
            matches!(
                part,
                MessagePart::ToolResult {
                    outcome: ToolOutcome::Stopped,
                    ..
                }
            )
        })
    })
}

/// With the arguments that are not valid.
fn calls(reply: &Message) -> impl Iterator<Item = (ToolCall, Option<String>)> {
    reply.tool_calls().map(|call| {
        let invalid = call.invalid_input.map(str::to_owned);
        let call = ToolCall {
            id: call.id.to_owned(),
            name: call.name.to_owned(),
            input: call.input.clone(),
            origin: String::new(),
        };
        (call, invalid)
    })
}

fn failed(id: &str, reason: &str, outcome: ToolOutcome) -> MessagePart {
    MessagePart::ToolResult {
        tool_use_id: id.to_owned(),
        content: vec![ResultContent::Text {
            text: reason.to_owned(),
        }],
        is_error: true,
        outcome,
        inputs: vec![],
        resources: vec![],
    }
}

fn invalid_arguments(raw: &str) -> String {
    match serde_json::from_str::<Value>(raw) {
        Ok(_) => "Arguments were not a JSON object".into(),
        Err(error) => format!("Arguments were not valid JSON: {error}"),
    }
}

#[cfg(test)]
mod tests {
    use std::slice::from_ref;

    use serde_json::json;

    use super::*;
    use crate::chat::tests::message;
    use crate::domain::MessageStatus;
    use crate::mcp::ToolOverrides;
    use crate::tools::{FakeToolRegistry, ToolRegistry};

    fn tools(always: &[&str]) -> Vec<ToolDef> {
        let registry = FakeToolRegistry::new(&["a", "b"]);
        for name in always {
            registry.set_approval(name, "fake", Approval::AlwaysAllow);
        }
        registry.tools(&ToolOverrides::default()).to_vec()
    }

    fn offering(names: &[&str], limit: u32) -> ToolLoop {
        let tools = FakeToolRegistry::new(names).tools(&ToolOverrides::default());
        let mut turn = ToolLoop::new(limit);
        turn.step_started(tools.iter().map(|tool| tool.spec.clone()).collect());
        turn
    }

    fn turn(limit: u32) -> ToolLoop {
        offering(&["a", "b"], limit)
    }

    /// Calls these tools, with the ids "0", "1" and so on.
    fn step(names: &[&str]) -> Message {
        let parts = names.iter().enumerate().map(|(id, name)| {
            let (name, invalid) = match name.split_once(' ') {
                Some((name, raw)) => (name, Some(raw.to_owned())),
                None => (*name, None),
            };
            MessagePart::ToolUse {
                id: id.to_string(),
                name: name.into(),
                input: json!({"id": id}),
                invalid_input: invalid,
                signatures: vec![],
            }
        });
        let status = MessageStatus::Complete;
        message(Role::Assistant, status, parts.collect())
    }

    /// Ids, texts and outcomes.
    fn short(results: &[MessagePart]) -> Vec<(String, String, ToolOutcome)> {
        let result = |part: &MessagePart| match part {
            MessagePart::ToolResult {
                tool_use_id,
                content,
                is_error,
                outcome,
                ..
            } => {
                assert_eq!(*is_error, *outcome != ToolOutcome::Ok);
                let [ResultContent::Text { text }] = &content[..] else {
                    panic!("{content:?}");
                };
                (tool_use_id.clone(), text.clone(), *outcome)
            }
            part => panic!("{part:?}"),
        };
        results.iter().map(result).collect()
    }

    fn results(expected: &[(&str, &str, ToolOutcome)]) -> Vec<(String, String, ToolOutcome)> {
        let own = |(id, text, outcome): &(&str, &str, _)| ((*id).into(), (*text).into(), *outcome);
        expected.iter().map(own).collect()
    }

    fn run(id: &str, name: &str) -> Next {
        Next::Run(ToolCall {
            id: id.into(),
            name: name.into(),
            input: json!({"id": id.parse::<u32>().unwrap()}),
            origin: "fake".into(),
        })
    }

    fn ok(text: &str) -> Vec<ResultContent> {
        vec![ResultContent::Text { text: text.into() }]
    }

    #[test]
    fn a_result_keeps_what_the_call_asked_for() {
        let tools = tools(&["a"]);
        let inputs = |parts: &[MessagePart]| -> Vec<Vec<ToolInput>> {
            let inputs = parts.iter().map(|part| match part {
                MessagePart::ToolResult { inputs, .. } => inputs.clone(),
                part => panic!("{part:?}"),
            });
            inputs.collect()
        };
        let mut turn = turn(5);
        // Nothing runs.
        turn.asked(ToolInput::UnsupportedForm);
        turn.step_ended(&step(&["a", "a", "b"]), &tools).unwrap();
        let sampling = ToolInput::Sampling {
            model: "m".into(),
            usage: crate::domain::Usage::default(),
        };
        for input in [&ToolInput::UnsupportedForm, &sampling] {
            turn.asked(input.clone());
            turn.asked(input.clone());
        }
        let ran = turn.ran("0", ok("x"), vec![], false, &tools).unwrap();
        let expected = [ToolInput::UnsupportedForm, sampling.clone(), sampling];
        assert_eq!(inputs(&ran.results), [expected]);
        assert_eq!(turn.inputs(), []);
        turn.asked(ToolInput::CancelledByServer);
        let stopped = inputs(&turn.stop());
        assert_eq!(stopped, [vec![ToolInput::CancelledByServer], vec![]]);
    }

    const DENIED: (&str, &str, ToolOutcome) =
        ("0", "The user denied this tool call.", ToolOutcome::Denied);

    #[test]
    fn no_calls_end_the_turn() {
        let progress = turn(1).step_ended(&step(&[]), &tools(&[]));
        assert_eq!(progress, None);
    }

    #[test]
    fn a_tool_runs_only_when_allowed() {
        let tools = tools(&[]);
        for decision in [Decision::AllowOnce, Decision::AlwaysAllow] {
            let mut turn = turn(5);
            // Not before it was asked.
            assert_eq!(turn.decide("0", decision, &tools), None);
            assert_eq!(
                turn.step_ended(&step(&["a", "a"]), &tools).unwrap().next,
                Next::Ask
            );
            assert!(turn.running().is_none());
            // For another call, and results nobody asked for.
            assert_eq!(turn.decide("1", decision, &tools), None);
            assert_eq!(turn.ran("0", ok("x"), vec![], false, &tools), None);
            let allowed = turn.decide("0", decision, &tools).unwrap();
            assert_eq!(allowed.next, run("0", "a"));
            // A second click.
            assert_eq!(turn.decide("0", decision, &tools), None);
            assert_eq!(turn.running().unwrap().id, "0");
            let next = turn.ran("0", ok("x"), vec![], false, &tools).unwrap();
            assert_eq!(
                short(&next.results),
                results(&[("0", "x", ToolOutcome::Ok)])
            );
            assert_eq!(next.next, Next::Ask);
            assert_eq!(turn.asking().unwrap().id, "1");
        }
    }

    #[test]
    fn a_denied_call_does_not_run() {
        let tools = tools(&["b"]);
        let mut turn = turn(5);
        turn.step_ended(&step(&["a", "b"]), &tools).unwrap();
        let denied = turn.decide("0", Decision::Deny, &tools).unwrap();
        assert_eq!(short(&denied.results), results(&[DENIED]));
        // The loop goes on.
        assert_eq!(denied.next, run("1", "b"));
        let last = turn.ran("1", ok("x"), vec![], true, &tools).unwrap();
        assert_eq!(
            short(&last.results),
            results(&[("1", "x", ToolOutcome::Error)])
        );
        assert_eq!(last.next, Next::Step);
    }

    #[test]
    fn an_answer_is_only_for_the_tool_that_was_shown() {
        let registry = FakeToolRegistry::new(&["a"]);
        let tools = || registry.tools(&ToolOverrides::default());
        for (names, reason) in [(&["a"][..], REPLACED), (&[], UNKNOWN)] {
            for decision in [Decision::AllowOnce, Decision::AlwaysAllow] {
                registry.offer(&["a"]);
                let mut turn = offering(&["a"], 5);
                turn.step_ended(&step(&["a"]), &tools()).unwrap();
                registry.offer(names);
                registry.set_origin("other");
                let refused = turn.decide("0", decision, &tools()).unwrap();
                let expected = results(&[("0", reason, ToolOutcome::NotRun)]);
                assert_eq!(short(&refused.results), expected);
                assert_eq!(refused.next, Next::Step);
            }
        }
    }

    #[test]
    fn allowed_tools_do_not_ask_until_that_is_revoked() {
        let mut turn = turn(5);
        let first = turn.step_ended(&step(&["a", "a"]), &tools(&["a"])).unwrap();
        assert_eq!(first.next, run("0", "a"));
        let second = turn.ran("0", ok("x"), vec![], false, &tools(&[])).unwrap();
        assert_eq!(second.next, Next::Ask);
    }

    #[test]
    fn calls_that_cannot_run() {
        let parse_error = "Arguments were not valid JSON: \
                           EOF while parsing a value at line 1 column 5";
        for (case, call, offered, reason) in [
            ("unknown", "x", "x", "Unknown tool"),
            ("not offered", "a", "b", "Unknown tool"),
            ("invalid", "a {\"q\":", "a", parse_error),
            (
                "no object",
                "a [1]",
                "a",
                "Arguments were not a JSON object",
            ),
        ] {
            let mut turn = offering(&[offered], 5);
            let progress = turn
                .step_ended(&step(&[call]), &tools(&["a", "b"]))
                .unwrap();
            let expected = results(&[("0", reason, ToolOutcome::NotRun)]);
            assert_eq!(short(&progress.results), expected, "{case}");
            assert_eq!(progress.next, Next::Step, "{case}");
        }
    }

    #[test]
    fn the_limit_ends_the_turn() {
        let limit = "Not run: tool call limit reached";
        let tools = tools(&["a"]);
        let mut turn = turn(2);
        turn.step_ended(&step(&["a"]), &tools).unwrap();
        let first = turn.ran("0", ok("x"), vec![], false, &tools).unwrap();
        assert_eq!(first.next, Next::Step);
        turn.step_ended(&step(&["a", "a", "b"]), &tools).unwrap();
        let last = turn.ran("0", ok("x"), vec![], false, &tools).unwrap();
        assert_eq!(last.next, Next::End);
        assert_eq!(
            short(&last.results),
            results(&[
                ("0", "x", ToolOutcome::Ok),
                ("1", limit, ToolOutcome::LimitReached),
                ("2", limit, ToolOutcome::LimitReached),
            ])
        );
        // Mistakes count too.
        let mut turn = offering(&[], 1);
        assert_eq!(
            turn.step_ended(&step(&["a"]), &tools).unwrap().next,
            Next::Step
        );
        assert_eq!(
            turn.step_ended(&step(&["a"]), &tools).unwrap().next,
            Next::End
        );
    }

    #[test]
    fn stop_answers_all_open_calls() {
        let text = "Stopped by the user";
        for (always, decided, first) in [
            (&[][..], false, text),
            (&["a"], false, STOPPED_RUNNING),
            (&[], true, STOPPED_RUNNING),
        ] {
            let tools = tools(always);
            let mut turn = turn(5);
            turn.step_ended(&step(&["a", "b"]), &tools).unwrap();
            if decided {
                turn.decide("0", Decision::AllowOnce, &tools);
            }
            let expected = |first| {
                results(&[
                    ("0", first, ToolOutcome::Stopped),
                    ("1", text, ToolOutcome::Stopped),
                ])
            };
            assert_eq!(short(&turn.stop()), expected(first));
            // Nothing that comes later runs.
            assert_eq!(turn.decide("0", Decision::AllowOnce, &tools), None);
            assert_eq!(turn.ran("0", ok("x"), vec![], false, &tools), None);
            assert_eq!(short(&stopped_results(&step(&["a", "b"]))), expected(text));
        }
    }

    #[test]
    fn a_call_waits_for_the_sign_in() {
        let text = "Sign-in required for X";
        let allowed = tools(&["a"]);
        let mut turn = turn(5);
        turn.step_ended(&step(&["a", "a"]), &allowed).unwrap();
        // Not the one that runs, and nobody waits yet.
        assert!(!turn.hold("1"));
        assert_eq!(turn.signed_in(&allowed), None);
        for _ in 0..MAX_SIGN_INS {
            assert!(turn.hold("0"));
            assert_eq!(turn.held().unwrap().id, "0");
            assert!(turn.running().is_none() && turn.asking().is_none());
            assert_eq!(turn.ran("0", ok("x"), vec![], false, &allowed), None);
            let again = turn.signed_in(&allowed).unwrap();
            assert_eq!(again.next, run("0", "a"));
        }
        assert!(!turn.hold("0"));
        let refused = turn.refused("0", text, &allowed).unwrap();
        let expected = results(&[("0", text, ToolOutcome::NotRun)]);
        assert_eq!(short(&refused.results), expected);
        assert_eq!(refused.next, run("1", "a"));
        // Counted for each call.
        assert!(turn.hold("1"));
        assert_eq!(turn.refused("0", text, &allowed), None);
        let skipped = turn.refused("1", text, &allowed).unwrap();
        assert_eq!(skipped.next, Next::Step);
    }

    #[test]
    fn what_a_held_call_asked_for_stays_with_it() {
        let allowed = tools(&["a"]);
        let asked = ToolInput::UnsupportedForm;
        let held = || {
            let mut turn = turn(5);
            turn.step_ended(&step(&["a", "a"]), &allowed).unwrap();
            assert!(turn.asked(asked.clone()));
            assert!(turn.hold("0"));
            assert_eq!(turn.inputs(), from_ref(&asked));
            turn
        };
        let inputs = |result: &MessagePart| match result {
            MessagePart::ToolResult { inputs, .. } => inputs.clone(),
            _ => panic!("no result"),
        };
        let mut turn = held();
        let skipped = turn.refused("0", "x", &allowed).unwrap();
        assert_eq!(inputs(&skipped.results[0]), from_ref(&asked));
        assert_eq!(turn.inputs(), []);
        let gone = held().signed_in(&[]).unwrap();
        assert_eq!(inputs(&gone.results[0]), from_ref(&asked));
        let stopped = held().stop();
        assert_eq!(inputs(&stopped[0]), from_ref(&asked));
        assert_eq!(inputs(&stopped[1]), vec![]);
    }

    #[test]
    fn a_held_call_has_not_run() {
        let allowed = tools(&["a"]);
        let held = || {
            let mut turn = turn(5);
            turn.step_ended(&step(&["a"]), &allowed).unwrap();
            assert!(turn.hold("0"));
            turn
        };
        let stopped = results(&[("0", STOPPED, ToolOutcome::Stopped)]);
        assert_eq!(short(&held().stop()), stopped);
        // The tool went away during the sign-in.
        let gone = held().signed_in(&[]).unwrap();
        let expected = results(&[("0", UNKNOWN, ToolOutcome::NotRun)]);
        assert_eq!(short(&gone.results), expected);
    }

    #[test]
    fn continue_is_offered_after_unsent_results() {
        let with = |outcome| {
            message(
                Role::Tool,
                MessageStatus::Complete,
                vec![failed("0", "x", outcome)],
            )
        };
        for (case, last, expected) in [
            ("limit", with(ToolOutcome::LimitReached), true),
            ("killed", with(ToolOutcome::Ok), true),
            ("stopped", with(ToolOutcome::Stopped), false),
            ("answered", step(&[]), false),
        ] {
            assert_eq!(
                can_continue([&step(&["a"]), &last].into_iter()),
                expected,
                "{case}"
            );
        }
        assert!(!can_continue([].into_iter()));
    }
}
