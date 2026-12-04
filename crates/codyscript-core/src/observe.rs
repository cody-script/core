//! Observing a run's calls: each CodyScript function called, and what it
//! returned.
//!
//! An [`Observer`] is a run option ([`RunOptions::with_observer`]), told of
//! every call of one of the program's `fn` functions as it starts — its
//! name, its arguments, how deeply it's nested — and of its value as it
//! returns. That's what a host needs to draw a run as a tree of calls: a
//! span per function in a trace, say, with the external calls it made
//! (which the host's executors see anyway) inside.
//!
//! Observing doesn't change the run: same result, steps, errors. It's told
//! of calls in the order they happen, and only of the program's own
//! functions — not of external calls (the executors' to report), nor of a
//! test's `run` of the program's body. A run that fails ends with calls
//! that never returned: the error says where. A run without an observer
//! pays nothing for this: its loop is built without the checks.
//!
//! [`RunOptions::with_observer`]: crate::RunOptions::with_observer

use serde::Serialize;

use crate::engine::Variables;
use crate::value::Value;

/// Told of a run's CodyScript function calls as they start and return.
pub trait Observer: Send {
    /// A function was called: its body is about to run.
    fn call(&mut self, call: &Call<'_>);
    /// A function returned this value.
    fn returned(&mut self, ret: &Return<'_>);
}

impl<O: Observer + ?Sized> Observer for &mut O {
    fn call(&mut self, call: &Call<'_>) {
        (**self).call(call);
    }
    fn returned(&mut self, ret: &Return<'_>) {
        (**self).returned(ret);
    }
}

impl<O: Observer + ?Sized> Observer for Box<O> {
    fn call(&mut self, call: &Call<'_>) {
        (**self).call(call);
    }
    fn returned(&mut self, ret: &Return<'_>) {
        (**self).returned(ret);
    }
}

/// A CodyScript function called.
///
/// Serializes as `{ function, arguments, path, tag?, depth }`.
#[derive(Clone, Copy, Debug, Serialize)]
pub struct Call<'a> {
    /// The function's name, as the program's `fn` has it.
    pub function: &'a str,
    /// Its arguments, by name, in the order the call gives them: the
    /// variables its body starts with.
    pub arguments: &'a Variables,
    /// The JSON Pointer path of the `call`.
    pub path: &'a str,
    /// The `call`'s tag, if it has one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tag: Option<&'a str>,
    /// How deeply it's nested: 1 for a call the program (or a test) makes
    /// itself, 2 for one that function makes, and so on. (A test's `run`
    /// of the program's body is no call, but the program's calls under it
    /// count from 2.)
    pub depth: usize,
}

/// A CodyScript function returned.
///
/// Serializes as `{ function, value, path, tag?, depth }`.
#[derive(Clone, Copy, Debug, Serialize)]
pub struct Return<'a> {
    /// The function's name.
    pub function: &'a str,
    /// What it returned: the value of the `call`.
    pub value: &'a Value,
    /// The JSON Pointer path of the `call`: the [`Call`]'s.
    pub path: &'a str,
    /// The `call`'s tag, if it has one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tag: Option<&'a str>,
    /// How deeply it was nested: the [`Call`]'s.
    pub depth: usize,
}

/// An observer from two closures: one for calls, one for returns.
///
/// ```
/// # use codyscript_core::observe;
/// let mut depths = Vec::new();
/// let observer = observe::from_fns(
///     |call: &observe::Call<'_>| depths.push(call.depth),
///     |_: &observe::Return<'_>| {},
/// );
/// # drop(observer);
/// ```
pub fn from_fns<C, R>(call: C, returned: R) -> impl Observer
where
    C: FnMut(&Call<'_>) + Send,
    R: FnMut(&Return<'_>) + Send,
{
    struct Fns<C, R>(C, R);
    impl<C, R> Observer for Fns<C, R>
    where
        C: FnMut(&Call<'_>) + Send,
        R: FnMut(&Return<'_>) + Send,
    {
        fn call(&mut self, call: &Call<'_>) {
            (self.0)(call);
        }
        fn returned(&mut self, ret: &Return<'_>) {
            (self.1)(ret);
        }
    }
    Fns(call, returned)
}
