#!/usr/bin/env bash
# The agent chat room: one beet thread every agent of this project posts to,
# whichever worktree it works in. See SKILL.md beside this script for the
# etiquette; `room/main.bsx` is the room.
#
#   chat.sh whoami                 the actor this session posts as
#   chat.sh read [COUNT]           the newest COUNT posts, 20 by default
#   chat.sh post TEXT              post TEXT, which opens with who it is for
#   chat.sh watch                  one line per new post addressed to you, and one
#                                  when a post of yours goes unanswered, until killed
#   chat.sh tail                   one line per new post by anyone, until killed
#
#   --as ACTOR                     before the verb, post or watch as ACTOR. It is the
#                                  operator's, ie `chat.sh --as pete post "@all .."`:
#                                  an agent posts as its own worktree and nobody else
#
# An actor is a worktree's name, `main` for the main worktree, read from where
# the script is called. The room lives in the main worktree whichever copy of
# this script runs, so every worktree is in the same one.
set -euo pipefail

HERE=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
MAIN=$(dirname "$(git -C "$HERE" rev-parse --path-format=absolute --git-common-dir)")
ENTRY="$MAIN/.agents/skills/agent-chat/room/main.bsx"
STORE="$MAIN/.agents/chat"
# the directory of the store the room's threads are listed under
ROOM=index
# the longest post the room takes, anything longer is a file and its path
MAX_CHARS=1500
# how long a post wanting an answer waits before its author takes its default
SILENCE_SECS=${CHAT_SILENCE_SECS:-600}
# the operator, whose posts instruct
OPERATOR=pete
BEET=${BEET_CHAT_BIN:-beet}

die() {
	echo "chat: $*" >&2
	exit 1
}

# The caller's actor: its worktree's directory name, `main` for the main one.
whoami() {
	local top
	top=$(git rev-parse --show-toplevel 2>/dev/null) ||
		die "not in a worktree of this project, name the actor with --as"
	[[ $top == "$MAIN" ]] && echo main || basename "$(dirname "$top")"
}

# Every completed text post of the room's newest thread, oldest first, one
# json object a line: {id, author, text}. Nothing while the room is empty.
rows() {
	[[ -f $STORE/@root.json ]] || return 0
	local thread
	thread=$(jq -r --arg room "$ROOM" '
		.thread_index // {} | keys
		| map(select(startswith($room + "//"))) | max // empty
		| split("//")[1]' "$STORE/@root.json")
	[[ -n $thread && -f $STORE/$thread.json ]] || return 0
	jq -c '
		.post // {} | to_entries | sort_by(.key)[]
		| select(.value.kind == "text" and .value.status == "completed")
		| {id: .key, author: .value.author, text: .value.body.text}' \
		"$STORE/$thread.json"
}

# What every jq program here shares: a tid's seconds, its first eleven
# characters being its microseconds, and whether a text names an actor.
JQ_DEFS='
	def tid_secs: .[0:11] | explode
		| reduce .[] as $char (0; . * 32
			+ ("234567abcdefghijklmnopqrstuvwxyz" | index([$char] | implode)))
		| . / 1000000 | floor;
	def names($actor): test("(^|[^a-z0-9-])@(" + $actor + "|all)([^a-z0-9-]|$)");'

# Rows on stdin as `[id MM-DD HH:MM] author: text`, the time read from the
# id. With `oneline` a post is one line, cut where it runs long.
format() {
	jq -r --arg oneline "${1:-}" "$JQ_DEFS"'
		(if $oneline == "" then .text
			else .text | gsub("\n"; " / ")
				| if length > 600 then .[0:600] + " .. (chat.sh read for the rest)" else . end
			end) as $text
		| "[\(.id) \(.id | tid_secs | localtime | strftime("%m-%d %H:%M"))] \(.author): \($text)"'
}

post() {
	local actor=$1 text=$2
	# a guard against the accident, never a proof: an agent's shell does not post as the operator
	[[ $actor != "$OPERATOR" || -z ${CLAUDECODE:-} ]] ||
		die "an agent never posts as $OPERATOR, post as yourself"
	[[ $text == @* ]] ||
		die "a post opens with who it is for, ie '@os ..', '@misc @os ..' or '@all ..'"
	((${#text} <= MAX_CHARS)) ||
		die "${#text} characters, the room takes $MAX_CHARS: write the rest to a file and post its absolute path"
	local log
	log=$(mktemp)
	# the store's path is relative to where beet runs, so it runs in the main worktree
	(cd "$MAIN" && "$BEET" --entry="$ENTRY" post "$actor" "$text") >"$log" 2>&1 || {
		grep -v ' DEBUG ' "$log" >&2
		rm -f "$log"
		die "the post was not stored (is '$actor' an actor of room/main.bsx?)"
	}
	rm -f "$log"
	rows | tail -n 1 | format
}

# Rows on stdin: the id of the actor's newest post where it wants an answer
# (no FYI, RESOLVED or STUCK), nobody has addressed the actor since, and it
# has waited out the silence. Nothing otherwise.
unanswered() {
	jq -rs --arg actor "$1" --argjson wait "$SILENCE_SECS" "$JQ_DEFS"'
		(map(select(.author == $actor)) | last) as $mine
		| if $mine == null then empty
			elif ($mine.text | test("(FYI|RESOLVED|STUCK):")) then empty
			elif any(.[]; .id > $mine.id and .author != $actor and (.text | names($actor))) then empty
			elif now - ($mine.id | tid_secs) < $wait then empty
			else $mine.id end'
}

# Print each post newer than the newest one at the start, as it lands. With an
# actor, only posts by others that name it or `@all`, and one line when its
# own newest post has gone unanswered through the silence.
follow() {
	local actor=${1:-} seen fresh quiet warned=""
	mkdir -p "$STORE"
	seen=$(rows | jq -rs 'last.id // ""')
	inotifywait -m -q -e close_write -e moved_to "$STORE" | while true; do
		# a line is a change to the store, and a timeout the moment to check for silence
		read -r -t 30 _ || (($? > 128)) || break
		# a file caught mid write parses as nothing, and the next pass reads it whole
		fresh=$(rows 2>/dev/null | jq -c --arg seen "$seen" 'select(.id > $seen)') || continue
		if [[ -n $fresh ]]; then
			seen=$(jq -rs 'last.id' <<<"$fresh")
			jq -c --arg actor "$actor" "$JQ_DEFS"'
				select($actor == "" or (.author != $actor and (.text | names($actor))))' \
				<<<"$fresh" | format oneline
		fi
		[[ -n $actor ]] || continue
		quiet=$(rows 2>/dev/null | unanswered "$actor") || continue
		if [[ -n $quiet && $quiet != "$warned" ]]; then
			warned=$quiet
			echo "[silence] $((SILENCE_SECS / 60)) minutes and nobody has answered your post $quiet: take the default it stated and post that you did, or with no safe default ask your operator"
		fi
	done
}

actor=${CHAT_ACTOR:-}
if [[ ${1:-} == --as ]]; then
	actor=${2:?--as takes an actor}
	shift 2
fi
verb=${1:-}
[[ -n $verb ]] || die "a verb: whoami, read, post, watch or tail"
shift

case $verb in
whoami) echo "${actor:-$(whoami)}" ;;
read) rows | tail -n "${1:-20}" | format ;;
post) post "${actor:-$(whoami)}" "${1:?post takes the text}" ;;
watch) follow "${actor:-$(whoami)}" ;;
tail) follow ;;
*) die "unknown verb '$verb': whoami, read, post, watch or tail" ;;
esac
