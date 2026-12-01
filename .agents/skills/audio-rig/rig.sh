#!/usr/bin/env bash
# The audio rig: virtual devices in PipeWire an agent speaks into and listens
# to, and a virtual camera it shows a known picture. See SKILL.md beside this
# script for the procedure; the measuring is the rig tests (`just test-av-rig`).
#
#   rig.sh with [UP_ARGS] -- CMD...                   up, run CMD, down whatever happens
#   rig.sh up [--feedback DELAY_S GAIN] [--camera] [--speech]
#                                                     load the devices; GAIN is linear,
#                                                     0.25 is -12 dB; --camera adds the
#                                                     virtual camera showing `pattern`;
#                                                     --speech a speech-dispatcher of the
#                                                     rig's own, speaking on its speaker
#   rig.sh down                                       remove everything the rig loaded
#   rig.sh say TEXT OUT.wav                           synthesize speech, 48 kHz mono
#   rig.sh tone FREQ SECONDS OUT.wav                  synthesize a tone, 48 kHz mono
#   rig.sh play FILE.wav                              play into the virtual microphone
#   rig.sh record OUT.wav SECONDS                     record the probe: left mic, right speaker
#   rig.sh split PROBE.wav                            PROBE.mic.wav and PROBE.speaker.wav
#   rig.sh transcribe FILE.wav                        FILE.md, by faster-whisper, keeping the GPU
#   rig.sh pattern OUT.{png,jpg}                      the picture the virtual camera shows
#
# Every device is the rig's own and named explicitly. The session's default
# sink and source are never changed, and `down` checks they were not.
set -euo pipefail

MIC=beet-rig-mic
SPEAKER=beet-rig-speaker
PROBE=beet-rig-probe
FEEDBACK=beet-rig-feedback
CAMERA=beet-rig-camera
STATE="${XDG_RUNTIME_DIR:-/tmp}/beet-rig"
# a stream of the rig's own never falls back to the operator's devices when
# its rig device goes, it errors instead
PINNED='{ node.dont-fallback = true node.dont-reconnect = true }'

die() { echo "rig: $*" >&2; exit 1; }

# the default sink and source, so `down` can prove they never changed
defaults() { echo "$(pactl get-default-sink) $(pactl get-default-source)"; }

# a node's id by its node.name
node_id() {
	pw-dump | python3 -c "
import json, sys
for o in json.load(sys.stdin):
    if o.get('info', {}).get('props', {}).get('node.name') == sys.argv[1]:
        print(o['id']); break
" "$1"
}

load_sink() {
	local name=$1 map=$2
	pactl load-module module-null-sink "sink_name=$name" \
		"sink_properties=device.description=$name" "channel_map=$map" \
		>> "$STATE/modules"
}

up() {
	local delay="" gain="" camera="" speech=""
	while [ $# -gt 0 ]; do
		case "$1" in
			--feedback)
				delay=${2:?feedback delay in seconds}
				gain=${3:?feedback gain, 0 to 1}
				shift 3
				;;
			--camera) camera=1; shift ;;
			--speech) speech=1; shift ;;
			*) die "unknown argument $1" ;;
		esac
	done
	[ -e "$STATE/modules" ] && die "already up; run \`rig.sh down\` first"
	mkdir -p "$STATE"
	defaults > "$STATE/defaults"
	: > "$STATE/modules"
	: > "$STATE/pids"
	load_sink "$MIC" mono
	load_sink "$SPEAKER" mono
	load_sink "$PROBE" front-left,front-right
	# both sinks' monitors into one stereo probe, so one recording holds both
	# sides on the same clock
	for _ in $(seq 50); do
		pw-link -i | grep -q "$PROBE:playback_FR" && break
		sleep 0.1
	done
	pw-link "$MIC:monitor_MONO" "$PROBE:playback_FL"
	pw-link "$SPEAKER:monitor_MONO" "$PROBE:playback_FR"
	if [ -n "$delay" ]; then
		# the speaker heard by the microphone, late and quieter, as an open
		# speaker in a room would be
		pw-loopback -n "$FEEDBACK" -c 1 -m '[ MONO ]' -C "$SPEAKER" -P "$MIC" \
			--capture-props='stream.capture.sink=true' \
			--playback-props="node.name=$FEEDBACK-out" -d "$delay" \
			> /dev/null 2>&1 &
		echo $! >> "$STATE/pids"
		local id=""
		for _ in $(seq 50); do
			id=$(node_id "$FEEDBACK-out")
			[ -n "$id" ] && break
			sleep 0.1
		done
		[ -n "$id" ] || die "the feedback loop never appeared"
		# wpctl's volume is cubic, so a linear gain is set as its cube root
		wpctl set-volume "$id" "$(python3 -c "print(float('$gain') ** (1 / 3))")"
	fi
	[ "$(defaults)" = "$(cat "$STATE/defaults")" ] || {
		down
		die "loading the rig changed the default sink or source"
	}
	[ -n "$camera" ] && camera_up
	[ -n "$speech" ] && speech_up
	echo "rig up: microphone $MIC, speaker $SPEAKER, probe $PROBE${delay:+, feedback ${delay}s at $gain}${camera:+, camera $CAMERA}${speech:+, speech-dispatcher}" >&2
}

# a speech-dispatcher of the rig's own on a private socket, espeak-ng alone
# speaking through PipeWire on the rig's speaker: the stock config also loads a
# `dummy` module that plays through aplay, which no sink setting reaches, and
# its pulse output (0.12.1) now and then never reports a message's end
speech_up() {
	local conf="$STATE/speechd"
	mkdir -p "$conf/modules" "$conf/log"
	cp /etc/speech-dispatcher/modules/espeak-ng.conf "$conf/modules/"
	cat > "$conf/speechd.conf" <<-CONF
		AudioOutputMethod "pipewire"
		LogDir "$conf/log"
		DefaultModule espeak-ng
		AddModule "espeak-ng" "sd_espeak-ng" "espeak-ng.conf"
	CONF
	PIPEWIRE_NODE=$SPEAKER speech-dispatcher -C "$conf" -c unix_socket \
		-S "$STATE/speechd.sock" -P "$STATE/speechd.pid" -t 600 \
		> /dev/null 2>&1 &
	for _ in $(seq 50); do
		[ -S "$STATE/speechd.sock" ] && return
		sleep 0.1
	done
	down
	die "the rig's speech-dispatcher never opened its socket"
}

# a v4l2loopback device of the rig's own, added through the module's control
# device (no root once the module is loaded, see SKILL.md), shown `pattern`
camera_up() {
	[ -w /dev/v4l2loopback ] || {
		down
		die "no writable /dev/v4l2loopback: load the module once as SKILL.md's \"The camera\" says"
	}
	local device
	device=$(v4l2loopback-ctl add -n "$CAMERA" -x 1) || { down; die "v4l2loopback-ctl add failed"; }
	echo "$device" > "$STATE/camera"
	pattern "$STATE/pattern.png"
	ffmpeg -loglevel error -re -loop 1 -framerate 30 -i "$STATE/pattern.png" \
		-f v4l2 -pix_fmt yuyv422 "$device" > /dev/null 2>&1 &
	echo $! >> "$STATE/pids"
	# capture appears once a producer writes, exclusive_caps hiding it before
	for _ in $(seq 50); do
		v4l2-ctl -d "$device" --list-formats 2> /dev/null | grep -q YUYV && return
		sleep 0.1
	done
	down
	die "the virtual camera never showed a frame"
}

down() {
	# everything playing or recording on a rig device goes before the devices
	# do, or it falls back to the operator's: every player and recorder aimed
	# at one, ie one a killed caller orphaned, and the rig's speech-dispatcher
	# with every module it ran, each named by its config or socket
	pkill -f -- "--target beet-rig-" 2> /dev/null || true
	pkill -f "$STATE/speechd" 2> /dev/null || true
	if [ -f "$STATE/pids" ]; then
		while read -r pid; do kill "$pid" 2> /dev/null || true; done < "$STATE/pids"
	fi
	if [ -f "$STATE/modules" ]; then
		while read -r module; do pactl unload-module "$module" 2> /dev/null || true; done < "$STATE/modules"
	fi
	# anything a crashed run left behind
	pactl list short modules | awk '/beet-rig/ { print $1 }' | while read -r module; do
		pactl unload-module "$module" 2> /dev/null || true
	done
	pkill -f "pw-loopback -n $FEEDBACK" 2> /dev/null || true
	if [ -f "$STATE/camera" ]; then
		# the producer is killed above; give the device a moment to let go
		sleep 0.2
		v4l2loopback-ctl delete "$(cat "$STATE/camera")" 2> /dev/null || true
	fi
	if [ -f "$STATE/defaults" ] && [ "$(defaults)" != "$(cat "$STATE/defaults")" ]; then
		echo "rig: WARNING the default sink or source changed while the rig was up: was $(cat "$STATE/defaults"), now $(defaults)" >&2
	fi
	rm -rf "$STATE"
	echo "rig down" >&2
}

with() {
	local args=()
	while [ $# -gt 0 ] && [ "$1" != "--" ]; do
		args+=("$1")
		shift
	done
	[ "${1:-}" = "--" ] || die "usage: rig.sh with [--feedback DELAY_S GAIN] -- CMD..."
	shift
	up "${args[@]}"
	trap down EXIT INT TERM
	# a speech client, ie a browser, reaches the rig's speech-dispatcher alone
	[ -S "$STATE/speechd.sock" ] && export SPEECHD_ADDRESS="unix_socket:$STATE/speechd.sock"
	RIG_MIC=$MIC RIG_SPEAKER=$SPEAKER "$@"
}

say() {
	local text=${1:?text} out=${2:?out.wav}
	espeak-ng -w "$out.espeak.wav" "$text"
	ffmpeg -loglevel error -y -i "$out.espeak.wav" -ar 48000 -ac 1 "$out"
	rm "$out.espeak.wav"
}

tone() {
	ffmpeg -loglevel error -y -f lavfi \
		-i "sine=frequency=${1:?frequency}:duration=${2:?seconds}" \
		-ar 48000 -ac 1 "${3:?out.wav}"
}

play() { pw-play --target "$MIC" -P "$PINNED" "${1:?file.wav}"; }

record() {
	timeout "${2:?seconds}" pw-record --target "$PROBE" \
		-P '{ stream.capture.sink = true node.dont-fallback = true node.dont-reconnect = true }' \
		--rate 48000 --channels 2 --format f32 "${1:?out.wav}" || true
}

split() {
	local probe=${1:?probe.wav} base=${1%.wav}
	ffmpeg -loglevel error -y -i "$probe" -af 'pan=mono|c0=c0' "$base.mic.wav"
	ffmpeg -loglevel error -y -i "$probe" -af 'pan=mono|c0=c1' "$base.speaker.wav"
}

pattern() {
	ffmpeg -loglevel error -y -f lavfi -i testsrc=size=640x480:rate=1 \
		-frames:v 1 "${1:?out.png}"
}

transcribe() {
	# --keep-gpu leaves the operator's dictation and speech daemons running
	~/me/arch-config/scripts/transcribe-file.sh --keep-gpu "${1:?file.wav}"
}

command=${1:-}
shift || true
case "$command" in
	with | up | down | say | tone | play | record | split | transcribe | pattern) "$command" "$@" ;;
	*) sed -n '2,19p' "${BASH_SOURCE[0]}" >&2; exit 2 ;;
esac
