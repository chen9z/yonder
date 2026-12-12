#!/bin/sh
# A stand-in for hc, for tests: no terminals are touched.
#   ls --json --label yonder.bot=nova   lists the terminal $FAKE_HC_TERMINAL (the
#                           bot nova's), or none if empty; what it runs
#                           (`agent`) is $FAKE_HC_AGENT, else pi
#   ls --json --label yonder.bot=X      the terminals labelled so, kept in
#                           $FAKE_HC_ROOT/terms/ (one file each: its address,
#                           then its labels), running $FAKE_HC_LS_AGENT
#                           (else pi), idle
#   read <t> --json         an empty screen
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
    if [ "$label" = yonder.bot=nova ]; then
        if [ -n "$FAKE_HC_TERMINAL" ]; then
            printf '{"hidden_finished":0,"terminals":[{"address":"%s","agent":"%s","state":"live","turn":1}]}\n' "$FAKE_HC_TERMINAL" "${FAKE_HC_AGENT:-pi}"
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
    if [ -n "$FAKE_HC_LABEL_ERROR" ]; then
        printf '{"error":{"kind":"%s","message":"the fake hc fails"}}\n' "$FAKE_HC_LABEL_ERROR" >&2
        exit 3
    fi
    log ">>> label $t $*"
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
*)
    # On stderr, as hc puts its errors.
    echo '{"error":{"kind":"usage","message":"the fake hc knows --version, ls, label, get, send, read, interrupt, keys and exec"}}' >&2
    exit 2
    ;;
esac
