//! Observing a run: each CodyScript function's call and return, in order,
//! with the run itself unchanged.

mod common;

use std::sync::{Arc, Mutex};

use codyscript_core::observe::{self, Observer};
use codyscript_core::{CompiledProgram, Engine, ErrorCode, RunOptions, Value, debug, value};
use common::*;

/// One event, as the tests check it.
#[derive(Clone, Debug, PartialEq)]
enum Seen {
    Call {
        function: String,
        arguments: Value,
        depth: usize,
        tag: Option<String>,
    },
    Return {
        function: String,
        value: Value,
        depth: usize,
    },
}

/// Keeps what it's told, where a test can read it after the run.
#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<Seen>>>);

impl Log {
    fn seen(&self) -> Vec<Seen> {
        self.0.lock().unwrap().clone()
    }
}

impl Observer for Log {
    fn call(&mut self, call: &observe::Call<'_>) {
        self.0.lock().unwrap().push(Seen::Call {
            function: call.function.to_owned(),
            arguments: Value::Object(call.arguments.clone()),
            depth: call.depth,
            tag: call.tag.map(str::to_owned),
        });
    }
    fn returned(&mut self, ret: &observe::Return<'_>) {
        self.0.lock().unwrap().push(Seen::Return {
            function: ret.function.to_owned(),
            value: ret.value.clone(),
            depth: ret.depth,
        });
    }
}

fn called(function: &str, arguments: Value, depth: usize) -> Seen {
    Seen::Call {
        function: function.to_owned(),
        arguments,
        depth,
        tag: None,
    }
}

fn returned(function: &str, value: Value, depth: usize) -> Seen {
    Seen::Return {
        function: function.to_owned(),
        value,
        depth,
    }
}

/// A fee, worked out by a function that calls another: two layers.
fn layered(engine: &Engine) -> CompiledProgram {
    engine
        .compile(&value!({
            "fn": {
                "fee": { "do": [
                    { "set": { "share": { "call": { "share": { "amount": { "ref": "amount" } } } } } },
                    { "if": { "x": "share > 300" }, "do": [{ "ret": 300 }] },
                    { "ret": { "ref": "share" } }
                ] },
                "share": { "do": [{ "ret": { "x": "amount * 0.03" } }] }
            },
            "do": [
                { "set": { "a": { "call": { "fee": { "amount": 1000 } } } } },
                { "set": { "b": { "call": { "fee": { "amount": 20000 } } } } },
                { "ret": { "x": "a + b" } }
            ]
        }))
        .unwrap()
}

#[test]
fn each_call_and_return_in_order_with_arguments_depth_and_value() {
    let program = layered(&engine());
    let log = Log::default();
    let result = program
        .run_blocking(RunOptions::new().with_observer(log.clone()))
        .unwrap();
    assert_eq!(result.value, value!(330));
    assert_eq!(
        log.seen(),
        [
            called("fee", value!({ "amount": 1000 }), 1),
            called("share", value!({ "amount": 1000 }), 2),
            returned("share", value!(30), 2),
            returned("fee", value!(30), 1),
            called("fee", value!({ "amount": 20000 }), 1),
            called("share", value!({ "amount": 20000 }), 2),
            returned("share", value!(600), 2),
            returned("fee", value!(300), 1),
        ]
    );
}

#[test]
fn a_call_carries_its_tag_and_path() {
    let program = engine()
        .compile(&value!({
            "fn": { "two": 2 },
            "do": [{ "ret": { "call": { "two": {} }, "tag": "the-call" } }]
        }))
        .unwrap();
    let mut seen = Vec::new();
    let observer = observe::from_fns(
        |call: &observe::Call<'_>| seen.push((call.path.to_owned(), call.tag.map(str::to_owned))),
        |_: &observe::Return<'_>| {},
    );
    program
        .run_blocking(RunOptions::new().with_observer(observer))
        .unwrap();
    assert_eq!(
        seen,
        [("/do/0/ret".to_owned(), Some("the-call".to_owned()))]
    );
}

#[test]
fn observing_changes_nothing_about_the_run() {
    let program = layered(&engine());
    let plain = program.run_blocking(RunOptions::new()).unwrap();
    let observed = program
        .run_blocking(RunOptions::new().with_observer(Log::default()))
        .unwrap();
    assert_eq!(plain, observed);
}

#[test]
fn a_debugged_run_is_observed_the_same() {
    let program = layered(&engine());
    let plain = Log::default();
    program
        .run_blocking(RunOptions::new().with_observer(plain.clone()))
        .unwrap();
    let debugged = Log::default();
    let steps = program.steps().into_iter().map(|s| s.breakpoint());
    program
        .run_blocking(
            RunOptions::new()
                .with_observer(debugged.clone())
                .with_debugger(steps, debug::from_fn(|_| debug::Action::StepInto)),
        )
        .unwrap();
    assert_eq!(plain.seen(), debugged.seen());
}

#[test]
fn a_failed_run_ends_with_calls_that_never_returned() {
    let program = engine()
        .compile(&value!({
            "fn": {
                "outer": { "do": [{ "ret": { "call": { "inner": {} } } }] },
                "inner": { "do": [{ "ret": { "x": "1 + 'a'" } }] }
            },
            "call": { "outer": {} }
        }))
        .unwrap();
    let log = Log::default();
    let error = program
        .run_blocking(RunOptions::new().with_observer(log.clone()))
        .unwrap_err();
    assert_eq!(error.code(), ErrorCode::TypeError);
    assert_eq!(
        log.seen(),
        [
            called("outer", value!({}), 1),
            called("inner", value!({}), 2)
        ]
    );
}

#[test]
fn a_tests_run_of_the_program_is_no_call_but_its_calls_are() {
    let program = engine()
        .compile(&value!({
            "fn": { "double": { "x": "n * 2" } },
            "tests": { "t": { "do": [
                { "expect": { "run": { "n": 2 } }, "eq": 4 },
                { "expect": { "call": { "double": { "n": 1 } } }, "eq": 2 }
            ] } },
            "call": { "double": { "n": { "ref": "n" } } }
        }))
        .unwrap();
    let log = Log::default();
    program
        .test("t")
        .unwrap()
        .run_blocking(RunOptions::new().with_observer(log.clone()))
        .unwrap();
    assert_eq!(
        log.seen(),
        [
            called("double", value!({ "n": 2 }), 2),
            returned("double", value!(4), 2),
            called("double", value!({ "n": 1 }), 1),
            returned("double", value!(2), 1),
        ]
    );
}

#[test]
fn events_serialize_as_documented() {
    let arguments = vars(value!({ "amount": 10 }));
    let call = observe::Call {
        function: "fee",
        arguments: &arguments,
        path: "/call",
        tag: Some("t"),
        depth: 1,
    };
    let ret = observe::Return {
        function: "fee",
        value: &value!(3),
        path: "/call",
        tag: None,
        depth: 1,
    };
    assert_eq!(
        through_cbor(&call),
        value!({ "function": "fee", "arguments": { "amount": 10 }, "path": "/call", "tag": "t", "depth": 1 })
    );
    assert_eq!(
        through_cbor(&ret),
        value!({ "function": "fee", "value": 3, "path": "/call", "depth": 1 })
    );
}

/// A serializable value as a `Value`, through CBOR: what any format carries.
fn through_cbor(value: &impl serde::Serialize) -> Value {
    let mut bytes = Vec::new();
    ciborium::into_writer(value, &mut bytes).unwrap();
    ciborium::from_reader(bytes.as_slice()).unwrap()
}
