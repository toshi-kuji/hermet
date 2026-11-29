#!/bin/sh
# Creates the storage for a development copy of the shop (mode dev in cloudflare.rs) with the Cloudflare REST API. Needs neither Node.js nor Wrangler.
#   - creates one D1 database and loads the files of db/migrations/DB into it, in order
#   - creates one KV namespace
#   - prints the environment variables mode dev reads (ctx.require_env in cloudflare.rs)
# Usage (in examples/shop):
#   export CLOUDFLARE_API_TOKEN=…  CLOUDFLARE_ACCOUNT_ID=…
#   sh tools/dev-env.sh <suffix for the names, e.g. alice>
# Requires curl, sed, and awk. If storage with the same name already exists, creation fails (nothing is overwritten).
set -eu
SUFFIX=${1:?give the suffix for the names (e.g. alice)}
# The suffix goes as is into the storage names and the JSON bodies. Check its format before building JSON or calling the API
# (added on 2026-11-22 in the review of PR #1; before that there was no check, and a name with spaces or " broke the JSON).
# Starts with a lowercase letter or digit, has only lowercase letters, digits, and -, does not end with -, up to 32 characters (also valid in the Worker name hermet-shop-dev-<name>)
case "$SUFFIX" in
  *[!a-z0-9-]* | -* | *- ) echo "the suffix ($SUFFIX) must start with a lowercase letter or digit, contain only lowercase letters, digits, and -, and not end with -" >&2; exit 2 ;;
esac
if [ "${#SUFFIX}" -gt 32 ]; then echo "the suffix ($SUFFIX) must be at most 32 characters" >&2; exit 2; fi
: "${CLOUDFLARE_API_TOKEN:?}" "${CLOUDFLARE_ACCOUNT_ID:?}"
API="https://api.cloudflare.com/client/v4/accounts/$CLOUDFLARE_ACCOUNT_ID"

# The token goes in a config on standard input, not in curl's arguments (so it does not show in the process list). --disable keeps the user's .curlrc out.
# The body is read from a temporary file.
BODY=$(mktemp); trap 'rm -f "$BODY"' EXIT
call() { # method, path, body (JSON; omit for none)
  printf '%s' "${3:-}" > "$BODY"
  {
    printf 'url = "%s"\nrequest = "%s"\nsilent\nshow-error\nmax-time = 120\n' "$API$2" "$1"
    printf 'header = "Authorization: Bearer %s"\nheader = "Content-Type: application/json"\n' "$CLOUDFLARE_API_TOKEN"
    if [ -n "${3:-}" ]; then printf 'data-binary = "@%s"\n' "$BODY"; fi
  } | curl --disable --config -
}
# Extracts the value of the first "key":"value" from a response. Stops unless it has "success":true
field() { # key, response
  case "$2" in *'"success":true'*) ;; *) echo "failed: $2" >&2; exit 1 ;; esac
  printf '%s' "$2" | sed -n "s/.*\"$1\":[ ]*\"\([^\"]*\)\".*/\1/p" | head -n 1
}
# Turns an SQL file into JSON {"sql":"…"}
sql_body() {
  printf '{"sql":"'
  sed -e 's/\\/\\\\/g' -e 's/"/\\"/g' -e "s/$(printf '\t')/\\\\t/g" "$1" | awk '{ printf "%s\\n", $0 }'
  printf '"}'
}

DB_NAME="hermet-shop-$SUFFIX"; KV_NAME="hermet-shop-sessions-$SUFFIX"
DB_ID=$(field uuid "$(call POST /d1/database "{\"name\":\"$DB_NAME\"}")")
KV_ID=$(field id "$(call POST /storage/kv/namespaces "{\"title\":\"$KV_NAME\"}")")
for file in db/migrations/DB/*.sql; do
  field success_marker "$(call POST "/d1/database/$DB_ID/query" "$(sql_body "$file")")" >/dev/null
done

cat <<VARS
# Created the storage and loaded the SQL. Mode dev of cloudflare.rs reads these variables; export them, then
# hermet check --mode dev, hermet deploy --mode dev (or hermet build --mode dev for local development):
export SHOP_DEV_NAME="$SUFFIX"
export SHOP_DEV_DB_ID="$DB_ID"
export SHOP_DEV_SESSIONS_ID="$KV_ID"
VARS
