//! Where `IDBTransaction.commit()` is missing (Safari before 15, Firefox before 74), or
//! throws, the store behaves exactly as it did before it committed explicitly: each
//! transaction commits by itself, every write lands, nothing panics and nothing is logged.

use super::commit_shadow::{prototype, restore_commit, Shadowed};
use super::*;
use contract::{append_all, tagged};
use js_sys::{Object, Reflect};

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
	restore_commit();
	writes_land_without_commit("test-commit-missing", None).await;
	// Restored for the tests that follow.
	assert!(Reflect::has(&prototype(), &"commit".into()).unwrap());
}

#[wasm_bindgen_test]
async fn test_writes_land_where_commit_is_not_a_function() {
	restore_commit();
	writes_land_without_commit("test-commit-not-a-function", Some(JsValue::from(42))).await;
}

#[wasm_bindgen_test]
async fn test_writes_land_where_commit_throws() {
	restore_commit();
	let throws = js_sys::Function::new_no_args("throw new TypeError('no commit here')");
	writes_land_without_commit("test-commit-throws", Some(throws.into())).await;
}

/// `commit()` on a transaction that has already finished throws `InvalidStateError`,
/// which is ignored.
#[wasm_bindgen_test]
async fn test_committing_a_finished_transaction_is_ignored() {
	restore_commit();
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
	restore_commit();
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

/// A test that fails with `commit` shadowed never drops its [`Shadowed`] (wasm32 panics do
/// not unwind). `restore_commit`, which every commit test starts with, puts the browser's
/// own `commit` back regardless, as often as it is called, and transactions commit again.
#[wasm_bindgen_test]
async fn test_restore_commit_undoes_a_shadow_that_was_never_dropped() {
	restore_commit();
	let Some(store) = persisted("test-commit-restore", 4096, 1000).await else {
		return;
	};
	let own = || Reflect::get(&prototype(), &"commit".into()).unwrap();
	let real = own();
	assert!(real.is_function());
	for with in [None, Some(JsValue::from(42))] {
		std::mem::forget(Shadowed::new(with));
		assert!(!Object::is(&own(), &real), "shadowed");
		restore_commit();
		restore_commit();
		assert!(Object::is(&own(), &real), "restored");
	}
	let transaction = idb::add(&store.db(), "commit-fallback-other", 1, "1").unwrap();
	assert!(committed(&transaction), "{:?}", refusal(&transaction));
	idb::completion(&transaction).await.unwrap();
	settle().await;
}
