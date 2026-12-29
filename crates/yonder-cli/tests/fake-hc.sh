#!/bin/sh
# A stand-in for hc, for tests: no terminals are touched.
#   ls --json [--label yonder.bot=nova]   lists the terminal $FAKE_HC_TERMINAL (the
#                           bot nova's), or none if empty (without a
#                           label, those of terms/ too, of status
#                           $FAKE_HC_LS_STATUS, else idle); what it runs
#                           (`agent`) is $FAKE_HC_AGENT, else pi
#   ls --json --label yonder.bot=X      the terminals labelled so, kept in
#                           $FAKE_HC_ROOT/terms/ (one file each: its address,
#                           then its labels), running $FAKE_HC_LS_AGENT
#                           (else pi), idle
#   read <t> --json         an empty screen
#   events --json           the terminal $FAKE_HC_GET_OUT, then what is
#                           written to $FAKE_HC_ROOT/events, as it is; its
#                           process in $FAKE_HC_ROOT/events.pid
#   interrupt <t> --json    logs ">>> interrupt <t>"; "stopped"
#   keys <t> <key>...       logs ">>> keys <t> <key>..."
#   label <t> <k=v>...      logs ">>> label <t> <k=v>..." and keeps the labels
#                           in terms/ (`k=` takes k away); with
#                           FAKE_HC_LABEL_ERROR=<kind>, fails with that kind,
#                           exit 3
#   get --json <t>          the terminal <t>, live, with its labels from terms/
#                           and its parent from parents/<t> (a file holding
#                           its address), else none; with
#                           FAKE_HC_GET_ERROR=<kind>, fails with that kind,
#                           exit 3; with FAKE_HC_GET_OUT, prints that instead
#   send [--json] <address> <text>   appends the address and the text to $FAKE_HC_LOG
# With FAKE_HC_SEND_ERROR=<kind>, send then fails as hc does (exit 5, the
# error on stderr): having typed the text first, unless the kind is
# not_found, which hc raises before typing.
#   exec [--on M] -- <argv...>       logs ">>> exec --on <M> -- <argv>"; runs
#                                    argv here
#   file read --json [--on M] --offset N [--limit L] -- <path>
#                                    logs ">>> file read --on <M> <path>"; the
#                                    lines of the file here, as hc gives them
#   run --json --bg --no-parent --cwd D --label L -- <worker> <task>
#                                    logs it; a new terminal, t50 on, its
#                                    label kept in terms/, without a task
#                                    labelled yonder.bot=<worker> too; with
#                                    FAKE_HC_RUN_ERROR=<kind>, fails with
#                                    that kind, exit 1
#   kill --json <t>                  logs ">>> kill <t>", and it is gone
#   --version                        "hc 0.0.0-fake"

log() { printf '%s\n' "$*" >> "${FAKE_HC_LOG:?set FAKE_HC_LOG}"; }
term() { printf '%s/terms/%s' "${FAKE_HC_ROOT:?set FAKE_HC_ROOT}" "$(printf %s "$1" | tr / _)"; }

case "$1" in
--version)
    echo "hc 0.0.0-fake"
    ;;
ls)
    label=
    while [ $# -gt 0 ]; do [ "$1" = --label ] && label=$2; shift; done
    if [ "$label" = yonder.bot=nova ] || { [ -z "$label" ] && [ -n "$FAKE_HC_TERMINAL" ]; }; then
        if [ -n "$FAKE_HC_TERMINAL" ]; then
            more=
            for f in "${FAKE_HC_ROOT:-/none}"/terms/*; do
                [ -z "$label" ] && [ -f "$f" ] && more="$more,{\"address\":\"$(head -1 "$f")\",\"agent\":\"pi\",\"status\":\"${FAKE_HC_LS_STATUS:-idle}\",\"state\":\"live\",\"turn\":1}"
            done
            printf '{"hidden_finished":0,"terminals":[{"address":"%s","agent":"%s","state":"live","turn":1}%s]}\n' "$FAKE_HC_TERMINAL" "${FAKE_HC_AGENT:-pi}" "$more"
        else
            echo '{"hidden_finished":0,"terminals":[]}'
        fi
        exit 0
    fi
    list=
    for f in "${FAKE_HC_ROOT:?set FAKE_HC_ROOT}"/terms/*; do
        [ -f "$f" ] || continue
        grep -qxF "$label" "$f" || continue
        a=$(head -1 "$f")
        list="$list${list:+,}{\"address\":\"$a\",\"agent\":\"${FAKE_HC_LS_AGENT:-pi}\",\"status\":\"idle\",\"state\":\"live\",\"turn\":1}"
    done
    printf '{"hidden_finished":0,"terminals":[%s]}\n' "$list"
    ;;
label)
    shift
    t=$1; shift
    log ">>> label $t $*"
    if [ -n "$FAKE_HC_LABEL_ERROR" ]; then
        printf '{"error":{"kind":"%s","message":"the fake hc fails"}}\n' "$FAKE_HC_LABEL_ERROR" >&2
        exit 3
    fi
    mkdir -p "${FAKE_HC_ROOT:?set FAKE_HC_ROOT}/terms"
    f=$(term "$t")
    [ -f "$f" ] || printf '%s\n' "$t" > "$f"
    for kv in "$@"; do
        k=${kv%%=*}
        { head -1 "$f"; tail -n +2 "$f" | grep -v "^$k="; } > "$f.new" || true
        mv "$f.new" "$f"
        [ "$kv" = "$k=" ] || printf '%s\n' "$kv" >> "$f"
    done
    echo '{"labels":{}}'
    ;;
get)
    [ "$2" = --json ] && shift
    t=$2
    if [ -n "$FAKE_HC_GET_ERROR" ]; then
        printf '{"error":{"kind":"%s","message":"the fake hc fails"}}\n' "$FAKE_HC_GET_ERROR" >&2
        exit 3
    fi
    if [ -n "$FAKE_HC_GET_OUT" ]; then
        printf '%s\n' "$FAKE_HC_GET_OUT"
        exit 0
    fi
    f=$(term "$t")
    labels=
    if [ -f "$f" ]; then
        for kv in $(tail -n +2 "$f"); do labels="$labels${labels:+,}\"${kv%%=*}\":\"${kv#*=}\""; done
    fi
    p="${FAKE_HC_ROOT:?set FAKE_HC_ROOT}/parents/$t"
    parent=null
    [ -f "$p" ] && parent="\"$(cat "$p")\""
    printf '{"address":"%s","labels":{%s},"parent":%s,"state":"live"}\n' "$t" "$labels" "$parent"
    ;;
run)
    if [ -n "$FAKE_HC_RUN_ERROR" ]; then
        printf '{"error":{"kind":"%s","message":"the fake hc fails"}}\n' "$FAKE_HC_RUN_ERROR" >&2
        exit 1
    fi
    dir="${FAKE_HC_ROOT:?set FAKE_HC_ROOT}/terms"
    mkdir -p "$dir"
    n=50
    while [ -f "$dir/t$n" ]; do n=$((n + 1)); done
    label=
    while [ $# -gt 0 ] && [ "$1" != -- ]; do
        case "$1" in --label) label=$2; shift ;; --cwd) cwd=$2; shift ;; esac
        shift
    done
    printf 't%s\n%s\n' "$n" "$label" > "$dir/t$n"
    # A bot, given nothing to do: labelled as its start does.
    [ $# = 2 ] && printf 'yonder.bot=%s\n' "$2" >> "$dir/t$n"
    log ">>> run $2 in $cwd as t$n${HC_TERMINAL_ID:+ from $HC_TERMINAL_ID}"
    log "$3"
    printf '{"address":"t%s"}\n' "$n"
    ;;
kill)
    log ">>> kill $3"
    rm -f "$(term "$3")"
    echo '{}'
    ;;
send)
    [ "$2" = --json ] && shift
    if [ "$FAKE_HC_SEND_ERROR" != not_found ]; then
        printf '>>> send to %s\n%s\n' "$2" "$3" >> "${FAKE_HC_LOG:?set FAKE_HC_LOG}"
    fi
    if [ -n "$FAKE_HC_SEND_ERROR" ]; then
        printf '{"error":{"kind":"%s","message":"the fake hc fails"}}\n' "$FAKE_HC_SEND_ERROR" >&2
        exit 5
    fi
    echo '{"started":true,"status":"working","turn":2}'
    ;;
read)
    echo '{"text":""}'
    ;;
events)
    mkdir -p "${FAKE_HC_ROOT:?set FAKE_HC_ROOT}"
    echo $$ > "$FAKE_HC_ROOT/events.pid"
    printf '{"channel":null,"seq":0,"terminals":[%s]}\n' "$FAKE_HC_GET_OUT"
    : >> "$FAKE_HC_ROOT/events"
    # As long as whoever runs it.
    n=0
    while kill -0 "$PPID" 2>/dev/null; do
        now=$(wc -l < "$FAKE_HC_ROOT/events")
        [ "$now" -gt "$n" ] && sed -n "$((n + 1)),$((now))p" "$FAKE_HC_ROOT/events"
        n=$((now))
        sleep 0.1
    done
    ;;
interrupt)
    log ">>> interrupt $2"
    echo '{"key":"esc","outcome":"stopped"}'
    ;;
keys)
    shift
    log ">>> keys $*"
    echo '{}'
    ;;
exec)
    shift
    machine=
    while [ $# -gt 0 ] && [ "$1" != -- ]; do
        case "$1" in
        --on) machine=$2; shift 2 ;;
        *) shift ;;
        esac
    done
    [ "$1" = -- ] && shift
    log ">>> exec --on ${machine:-local} -- $*"
    "$@"
    ;;
file)
    shift 2
    machine= offset=1 limit=
    while [ $# -gt 0 ] && [ "$1" != -- ]; do
        case "$1" in
        --on) machine=$2; shift 2 ;;
        --offset) offset=$2; shift 2 ;;
        --limit) limit=$2; shift 2 ;;
        *) shift ;;
        esac
    done
    log ">>> file read --on ${machine:-local} $2"
    python3 -I -c '
import json, sys
lines = open(sys.argv[1], encoding="utf-8").read().splitlines(keepends=True)
offset, limit = int(sys.argv[2]), sys.argv[3]
if offset > max(len(lines), 1):
    sys.stderr.write(json.dumps({"error": {"kind": "invalid_params", "message": "offset %d: the file has %d lines" % (offset, len(lines))}}) + "\n")
    sys.exit(6)
got = lines[offset - 1:] if limit == "" else lines[offset - 1:offset - 1 + int(limit)]
print(json.dumps({"first": offset, "last": offset - 1 + len(got), "lines": len(lines), "text": "".join(got)}))
' "$2" "$offset" "$limit"
    ;;
*)
    # On stderr, as hc puts its errors.
    echo '{"error":{"kind":"usage","message":"the fake hc knows --version, ls, label, get, send, run, kill, read, events, interrupt, keys, exec and file read"}}' >&2
    exit 2
    ;;
esac
