//! Rewriting a stream of messages in place, for what takes its own out of one
//! or hands it on as another surface's before anything else reads it.
use beet_core::prelude::*;
use bevy::ecs::message::MessageCursor;

/// Puts what `func` makes of each of `messages` since `cursor` in its place,
/// for every reader yet to see them.
pub fn rewrite<T: Message + Clone + PartialEq, Left: IntoIterator<Item = T>>(
	messages: &mut Messages<T>,
	cursor: &mut MessageCursor<T>,
	func: impl FnMut(T) -> Left,
) {
	let unread = unread(messages, cursor);
	let left = unread.iter().cloned().flat_map(func).collect();
	replace(messages, cursor, &unread, left);
}

/// Each of `messages` since `cursor`.
pub fn unread<T: Message + Clone>(
	messages: &Messages<T>,
	cursor: &mut MessageCursor<T>,
) -> Vec<T> {
	cursor.read(messages).cloned().collect()
}

/// Puts `left` in the place of the `unread`, `cursor` then past them. What is
/// already the same is left alone.
pub fn replace<T: Message + PartialEq>(
	messages: &mut Messages<T>,
	cursor: &mut MessageCursor<T>,
	unread: &[T],
	left: Vec<T>,
) {
	if left != unread {
		messages.clear();
		messages.write_batch(left);
	}
	*cursor = messages.get_cursor_current();
}

/// Takes the first of `items` equal to `item`, whether there was one, for a
/// message that comes in two streams, taken from one and then the other.
#[cfg(feature = "views")]
pub fn take_equal<T: PartialEq>(items: &mut Vec<T>, item: &T) -> bool {
	items
		.iter()
		.position(|taken| taken == item)
		.map(|index| items.remove(index))
		.is_some()
}
