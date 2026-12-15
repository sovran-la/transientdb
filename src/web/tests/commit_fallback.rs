//! Where `IDBTransaction.commit()` is missing (Safari before 15, Firefox before 74), or
//! throws, the store behaves exactly as it did before it committed explicitly: each
//! transaction commits by itself, every write lands, nothing panics and nothing is logged.

use super::*;
use contract::{append_all, tagged};
use js_sys::{Object, Reflect};

/// `IDBTransaction.prototype`, where `commit` is defined.
fn prototype() -> Object {
	let class = Reflect::get(&js_sys::global(), &"IDBTransaction".into()).unwrap();
	Reflect::get(&class, &"prototype".into())
		.unwrap()
		.unchecked_into()
}

/// `IDBTransaction.prototype.commit` replaced, or deleted with `None`, until dropped.
struct Shadowed(JsValue);

impl Shadowed {
	fn new(with: Option<JsValue>) -> Self {
		let proto = prototype();
		let original = Object::get_own_property_descriptor(&proto, &"commit".into());
		assert!(!original.is_undefined(), "this browser has no commit()");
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
		Self(original)
	}
}

impl Drop for Shadowed {
	fn drop(&mut self) {
		Object::define_property(&prototype(), &"commit".into(), self.0.unchecked_ref());
	}
}

/// A store's writes, as an app makes them, with `commit` shadowed: each lands, with no
/// warning, and none of their transactions is committed explicitly.
async fn writes_land_without_commit(db_name: &str, with: Option<JsValue>) {
	let Some(mut store) = persisted(db_name, 4096, 3).await else {
		return;
	};
	warnings();
	let shadowed = Shadowed::new(with);

	// Directly: the transaction is still active once the add is issued, as before.
	let transaction = idb::add(&store.db(), "commit-fallback-other", 1, "1").unwrap();
	assert_eq!(refusal(&transaction), None);
	idb::completion(&transaction).await.unwrap();

	append_all(&mut store, &tagged(0..4));
	settle().await;
	assert_eq!(
		persisted_values(&store).await,
		tagged(1..4),
		"appended and trimmed"
	);
	let items = store.fetch(2, 4096).unwrap().unwrap();
	store.remove(items).unwrap();
	settle().await;
	assert_eq!(persisted_values(&store).await, tagged(3..4), "removed");
	store.reset();
	settle().await;
	assert!(records(&store).await.is_empty(), "reset");

	// An adoption moves a dead tab's items.
	let dead = {
		let mut dead = WebStore::new(config(db_name, 4096, 1000)).await;
		append_all(&mut dead, &tagged(5..7));
		dead.tab()
	};
	store.adopt_now().await;
	assert_eq!(queued(&store), tagged(5..7));
	assert_eq!(persisted_values(&store).await, tagged(5..7));
	assert!(values_under(&store, &dead).await.is_empty());

	drop(shadowed);
	assert!(warnings().is_empty(), "{:?}", warnings());
	store.reset();
	settle().await;
}

#[wasm_bindgen_test]
async fn test_writes_land_where_commit_is_missing() {
	writes_land_without_commit("test-commit-missing", None).await;
	// Restored for the tests that follow.
	assert!(Reflect::has(&prototype(), &"commit".into()).unwrap());
}

#[wasm_bindgen_test]
async fn test_writes_land_where_commit_is_not_a_function() {
	writes_land_without_commit("test-commit-not-a-function", Some(JsValue::from(42))).await;
}

#[wasm_bindgen_test]
async fn test_writes_land_where_commit_throws() {
	let throws = js_sys::Function::new_no_args("throw new TypeError('no commit here')");
	writes_land_without_commit("test-commit-throws", Some(throws.into())).await;
}

/// `commit()` on a transaction that has already finished throws `InvalidStateError`,
/// which is ignored.
#[wasm_bindgen_test]
async fn test_committing_a_finished_transaction_is_ignored() {
	let Some(store) = persisted("test-commit-finished", 4096, 1000).await else {
		return;
	};
	let transaction = idb::add(&store.db(), "commit-fallback-other", 1, "1").unwrap();
	idb::completion(&transaction).await.unwrap();
	let commit: js_sys::Function = Reflect::get(&transaction, &"commit".into())
		.unwrap()
		.unchecked_into();
	let thrown = commit.call0(&transaction).unwrap_err();
	assert_eq!(error_name(&thrown), "InvalidStateError");
	idb::commit(&transaction);
	assert_eq!(
		values_under(&store, "commit-fallback-other").await,
		vec![json!(1)]
	);
	settle().await;
}

/// `commit()` on a transaction that has been aborted throws too, which is ignored: the
/// abort stands and nothing lands.
#[wasm_bindgen_test]
async fn test_committing_an_aborted_transaction_is_ignored() {
	let Some(store) = persisted("test-commit-aborted", 4096, 1000).await else {
		return;
	};
	let (transaction, objects) = idb::begin_write(&store.db()).unwrap();
	objects
		.add(&idb::to_js(&idb::record("commit-fallback-other", 1, "1")).unwrap())
		.unwrap();
	let done = idb::completion(&transaction);
	transaction.abort().unwrap();
	idb::commit(&transaction);
	assert!(done.await.is_err(), "the abort stands");
	assert!(records(&store).await.is_empty());
	settle().await;
}
