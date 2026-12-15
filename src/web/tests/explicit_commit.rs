//! Each write transaction the store opens for an add, a delete or a clear is committed
//! explicitly, right after its last request, where the browser has
//! `IDBTransaction.commit()`: a transaction left to commit by itself can be lost if the
//! page goes away first. Committing makes it refuse any further request (see
//! [`committed`]), which is what these tests look for straight after each write is issued.

use super::commit_shadow::restore_commit;
use super::*;
use std::cell::RefCell;
use std::rc::Rc;

/// The tab the direct `idb` calls write under, so they never touch the store's own records.
const OTHER_TAB: &str = "explicit-commit-other-tab";

#[wasm_bindgen_test]
async fn test_add_commits_its_transaction() {
	restore_commit();
	let Some(store) = persisted("test-explicit-commit-add", 4096, 1000).await else {
		return;
	};
	let db = store.db();
	let transaction = idb::add(&db, OTHER_TAB, 1, "\"added\"").unwrap();
	assert!(committed(&transaction), "{:?}", refusal(&transaction));
	idb::completion(&transaction).await.unwrap();
	assert_eq!(values_under(&store, OTHER_TAB).await, vec![json!("added")]);
	settle().await;
}

#[wasm_bindgen_test]
async fn test_delete_commits_its_transaction() {
	restore_commit();
	let Some(store) = persisted("test-explicit-commit-delete", 4096, 1000).await else {
		return;
	};
	let db = store.db();
	for seq in 1..=3 {
		idb::completion(&idb::add(&db, OTHER_TAB, seq, &seq.to_string()).unwrap())
			.await
			.unwrap();
	}
	let transaction = idb::delete(&db, OTHER_TAB, &[1, 3]).unwrap();
	assert!(committed(&transaction), "{:?}", refusal(&transaction));
	idb::completion(&transaction).await.unwrap();
	assert_eq!(values_under(&store, OTHER_TAB).await, vec![json!(2)]);
	settle().await;
}

#[wasm_bindgen_test]
async fn test_clear_commits_its_transaction() {
	restore_commit();
	let Some(store) = persisted("test-explicit-commit-clear", 4096, 1000).await else {
		return;
	};
	let db = store.db();
	idb::completion(&idb::add(&db, OTHER_TAB, 1, "1").unwrap())
		.await
		.unwrap();
	let transaction = idb::clear(&db).unwrap();
	assert!(committed(&transaction), "{:?}", refusal(&transaction));
	idb::completion(&transaction).await.unwrap();
	assert!(records(&store).await.is_empty());
	settle().await;
}

/// Commits `count` transactions since the last call, every one of them committed and
/// still finishing: issued and committed during the call that just returned.
fn assert_committed(count: usize, what: &str) {
	let commits = commits();
	assert_eq!(commits.len(), count, "{what}: commits");
	for transaction in &commits {
		assert!(committed(transaction), "{what}: {:?}", refusal(transaction));
	}
}

/// Each of the store's writes, `append` (and the drop it makes past `max_items`),
/// `remove` and `reset`, commits its transaction during the call, and its effect lands.
#[wasm_bindgen_test]
async fn test_every_store_write_commits_during_the_call() {
	restore_commit();
	let db_name = "test-explicit-commit-store";
	let Some(mut store) = persisted(db_name, 4096, 2).await else {
		return;
	};
	commits();
	warnings();

	store.append(json!("a")).unwrap();
	assert_committed(1, "append");
	store.append(json!("b")).unwrap();
	assert_committed(1, "append");
	// Past max_items: the add, and the delete of the oldest.
	store.append(json!("c")).unwrap();
	assert_committed(2, "append past max_items");
	assert_eq!(persisted_values(&store).await, vec![json!("b"), json!("c")]);

	let items = store.fetch(1, 4096).unwrap().unwrap();
	store.remove(items).unwrap();
	assert_committed(1, "remove");
	assert_eq!(persisted_values(&store).await, vec![json!("c")]);

	store.reset();
	assert_committed(1, "reset");
	assert!(records(&store).await.is_empty());
	assert!(warnings().is_empty(), "{:?}", warnings());
}

/// Writes nothing in memory-only mode, so commits nothing either.
#[wasm_bindgen_test]
async fn test_a_closed_store_commits_nothing() {
	restore_commit();
	let db_name = "test-explicit-commit-closed";
	let Some(mut store) = persisted(db_name, 4096, 1000).await else {
		return;
	};
	store.shared.closed.set(true);
	commits();
	store.append(json!("a")).unwrap();
	let items = store.fetch(1, 4096).unwrap().unwrap();
	store.remove(items).unwrap();
	store.reset();
	assert!(commits().is_empty());
}

/// An adoption's move is left to commit by itself: committing it from the handler that
/// issues its writes would, in Firefox, let it commit in part (see
/// `adopt_records::test_an_aborted_adoption_changes_nothing`). The trim past `max_items`
/// that follows is an ordinary delete, and commits during the pass.
#[wasm_bindgen_test]
async fn test_adoption_leaves_its_move_to_commit_by_itself() {
	restore_commit();
	let db_name = "test-explicit-commit-adopt";
	let Some(b) = persisted(db_name, 4096, 2).await else {
		return;
	};
	let dead = {
		let mut store = WebStore::new(config(db_name, 4096, 1000)).await;
		contract::append_all(&mut store, &contract::tagged(0..3));
		store.tab()
	};
	commits();
	warnings();
	let hooked = Rc::new(RefCell::new(None));
	takeover::BEFORE_COMMIT.set(Some(Box::new({
		let hooked = hooked.clone();
		move |transaction: &web_sys::IdbTransaction| {
			*hooked.borrow_mut() = Some(transaction.clone());
		}
	})));
	b.adopt_now().await;
	let the_move = hooked.take().expect("no move reached its commit");
	let commits = commits();
	assert_eq!(commits.len(), 1, "the trim only");
	assert_ne!(commits[0], the_move);
	assert_eq!(queued(&b), contract::tagged(1..3));
	settle().await;
	assert_eq!(persisted_values(&b).await, contract::tagged(1..3));
	assert!(values_under(&b, &dead).await.is_empty());
	let warned = warnings();
	assert_eq!(warned.len(), 1, "{warned:?}");
	assert!(
		warned[0].starts_with("Dropping the 1 oldest items"),
		"{warned:?}"
	);
}
