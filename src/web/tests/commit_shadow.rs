//! Shadowing `IDBTransaction.prototype.commit`, for the tests of a browser without it, and
//! putting it back.
//!
//! wasm32 panics do not unwind, so a test that fails while `commit` is shadowed never
//! drops its [`Shadowed`]. Every test that depends on `commit` being there, or shadows
//! it, starts with [`restore_commit`], so that such a failure cannot spread to the tests
//! after it.

use super::*;
use js_sys::{Object, Reflect};

thread_local! {
	/// `commit`'s own property descriptor on the prototype, as the browser defines it:
	/// `undefined` if it has none. Taken by the first [`restore_commit`], before anything
	/// is shadowed.
	static ORIGINAL: JsValue = Object::get_own_property_descriptor(&prototype(), &"commit".into());
}

/// `IDBTransaction.prototype`, where `commit` is defined.
pub(super) fn prototype() -> Object {
	let class = Reflect::get(&js_sys::global(), &"IDBTransaction".into()).unwrap();
	Reflect::get(&class, &"prototype".into())
		.unwrap()
		.unchecked_into()
}

/// Puts the browser's own `IDBTransaction.prototype.commit` back, if a test shadowed it
/// and did not get to restore it. Does nothing otherwise.
pub(super) fn restore_commit() {
	ORIGINAL.with(|original| {
		let proto = prototype();
		if original.is_undefined() {
			Reflect::delete_property(&proto, &"commit".into()).unwrap();
		} else {
			Object::define_property(&proto, &"commit".into(), original.unchecked_ref());
		}
	});
}

/// `IDBTransaction.prototype.commit` replaced, or deleted with `None`, until dropped.
pub(super) struct Shadowed;

impl Shadowed {
	pub(super) fn new(with: Option<JsValue>) -> Self {
		restore_commit();
		assert!(
			!ORIGINAL.with(JsValue::is_undefined),
			"this browser has no commit()"
		);
		let proto = prototype();
		match with {
			Some(value) => {
				let descriptor = Object::new();
				Reflect::set(&descriptor, &"value".into(), &value).unwrap();
				Reflect::set(&descriptor, &"configurable".into(), &true.into()).unwrap();
				Object::define_property(&proto, &"commit".into(), &descriptor);
			}
			None => {
				assert!(Reflect::delete_property(&proto, &"commit".into()).unwrap());
			}
		}
		Self
	}
}

impl Drop for Shadowed {
	fn drop(&mut self) {
		restore_commit();
	}
}
