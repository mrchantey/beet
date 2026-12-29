//! JSON a value a line, bytes among it `{"$bytes": "<base64>"}` as every
//! [`AtprotoValue`]'s are, and what carries such lines over a byte stream.
//!
//! A program's stdio, a socket and a response's body carry the same lines:
//! what reads one reads any, each as it comes. A file of them, read whole and
//! perhaps compressed, is `beet_core`'s `jsonl_ext`.
use async_channel::Receiver;
use async_channel::Sender;
use beet_core::prelude::*;
use futures_lite::AsyncBufReadExt;
use futures_lite::AsyncRead;
use futures_lite::AsyncWrite;
use futures_lite::AsyncWriteExt;
use futures_lite::io::BufReader;

/// The line `value` is, its newline included.
///
/// ## Errors
/// Errors where it has no JSON form.
pub fn to_line<T: serde::Serialize>(value: &T) -> Result<String> {
	let mut line = AtprotoValue::from_serde(value)?.to_json_string();
	line.push('\n');
	line.xok()
}

/// The value `line` holds, its newline there or not.
///
/// ## Errors
/// Errors where it is no `T`.
pub fn parse_line<T: serde::de::DeserializeOwned>(line: &str) -> Result<T> {
	AtprotoValue::parse_json(line)?.into_serde()
}

/// Sends each line read of `input` to `lines`, without its newline, until
/// either is gone. One cut short by its writer's end is no line.
pub async fn read(input: impl Unpin + AsyncRead, lines: Sender<String>) {
	let mut input = BufReader::new(input);
	loop {
		let mut line = String::new();
		if input.read_line(&mut line).await.is_err() || line.pop() != Some('\n')
		{
			break;
		}
		if line.ends_with('\r') {
			line.pop();
		}
		if lines.send(line).await.is_err() {
			break;
		}
	}
}

/// Writes each of `lines` to `output`, a newline after any without one, until
/// no more can come, `output` then closed.
///
/// ## Errors
/// Errors where `output` takes no more.
pub async fn write(
	mut output: impl Unpin + AsyncWrite,
	lines: Receiver<String>,
) -> Result {
	while let Ok(mut line) = lines.recv().await {
		if !line.ends_with('\n') {
			line.push('\n');
		}
		output.write_all(line.as_bytes()).await?;
		output.flush().await?;
	}
	output.close().await?;
	OK
}

#[cfg(test)]
mod test {
	use super::*;

	#[beet_core::test]
	async fn carries_whole_lines() {
		let (sender, lines) = async_channel::unbounded();
		read(&b"one\r\n\n\"two\"\ncut"[..], sender).await;
		let mut read = Vec::new();
		while let Ok(line) = lines.recv().await {
			read.push(line);
		}
		read.xpect_eq(vec!["one", "", "\"two\""]);
		parse_line::<String>(&read[2]).unwrap().xpect_eq("two");

		let (sender, lines) = async_channel::unbounded();
		sender.try_send(to_line(&"a").unwrap()).unwrap();
		sender.try_send("b".into()).unwrap();
		drop(sender);
		let mut written = futures_lite::io::Cursor::new(Vec::new());
		write(&mut written, lines).await.unwrap();
		written.into_inner().xpect_eq(b"\"a\"\nb\n".to_vec());
	}
}
