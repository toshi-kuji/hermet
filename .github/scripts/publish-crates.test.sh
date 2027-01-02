#!/usr/bin/env bash
# Tests publish-crates.sh without crates.io: the index is a folder served by a local web server, and `cargo` is a
# stand-in that records how it was called and behaves as the case says. Nothing is published. Needs bash, curl and Node.js.
# The steps are run as the Release workflow runs them: for each crate in order, `verify` without
# the token, then `publish` with it, stopping at the first that fails. The last check reads that order from the workflow.
set -uo pipefail
here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
mkdir -p "$work/index" "$work/bin"
# The stand-in index: the system picks a free port (port 0) and the server says which, so a port in use on the machine
# cannot make the cases fail. If it does not start, the test stops here and says so
node -e 'const { existsSync, readFileSync, renameSync, statSync, writeFileSync } = require("node:fs");
const [folder, port] = process.argv.slice(1);
const server = require("node:http").createServer((request, response) => {
  const file = folder + new URL(request.url, "http://index").pathname;
  if (request.url === "/") return response.end();
  if (!existsSync(file) || !statSync(file).isFile()) return response.writeHead(404).end();
  response.end(readFileSync(file));
}).listen(0, "127.0.0.1", () => {
  writeFileSync(port + ".tmp", String(server.address().port));
  renameSync(port + ".tmp", port);
});' "$work/index" "$work/port" >/dev/null 2>&1 &
server=$!
trap 'kill $server 2>/dev/null; rm -rf "$work"' EXIT
for _ in $(seq 100); do [ -s "$work/port" ] && break; sleep 0.1; done
port=$(cat "$work/port" 2>/dev/null || true)
ready=0
if [ -n "$port" ]; then
  for _ in $(seq 50); do curl -s -o /dev/null "http://127.0.0.1:$port/" && { ready=1; break; }; sleep 0.1; done
fi
[ "$ready" = 1 ] || { echo "The stand-in index did not start (the Node.js server above, on 127.0.0.1 and a port the system picks): no case was run." >&2; exit 1; }
# A stand-in for curl, for the cases where a read of the index fails: it fails the reads numbered from CURL_FAIL_FROM to
# CURL_FAIL_TO (counted over one run of the steps) as an index that cannot be reached, and is the real curl otherwise
real_curl=$(command -v curl)
cat > "$work/bin/curl" <<'STUB'
#!/usr/bin/env bash
[ -z "${CARGO_REGISTRY_TOKEN:-}" ] || { echo "error: index read with token" >&2; exit 99; }
n=$(( $(cat "$CURL_COUNT" 2>/dev/null || echo 0) + 1 )); echo "$n" > "$CURL_COUNT"
echo "$*" >> "$CURL_ARGS"
if [ -n "${CURL_FAIL_FROM:-}" ] && [ "$n" -ge "$CURL_FAIL_FROM" ] && [ "$n" -le "${CURL_FAIL_TO:-$CURL_FAIL_FROM}" ]; then exit 7; fi
exec "$REAL_CURL" "$@"
STUB
chmod +x "$work/bin/curl"

# The stand-in for cargo. `cargo package` (the build of verify) succeeds, except in the mode unbuildable, and fails
# if it is given the token. `cargo publish` follows CARGO_MODE: ok and unbuildable (lists the version at once), late
# (lists it after 2 seconds, as an index that is behind), never (uploads and never lists), exists (fails with cargo's
# "already exists" and lists it), refused (fails with another error)
cat > "$work/bin/cargo" <<'STUB'
#!/usr/bin/env bash
echo "cargo $*" >> "$CALLS"
command=$1
options=" $* "
name=""
while [ $# -gt 0 ]; do
  case "$1" in
    -p) name=$2; shift ;;
    --manifest-path) name=$(basename "$(dirname "$2")"); shift ;;
  esac
  shift
done
archive="$CARGO_TARGET_DIR/package/$name-$V.crate"
if [ "$command" = package ]; then
  [ -z "${CARGO_REGISTRY_TOKEN:-}" ] || { echo "error: cargo package ran with the token" >&2; exit 99; }
  [ "$CARGO_MODE" != unbuildable ] || { echo "error: could not compile" >&2; exit 101; }
  mkdir -p "$(dirname "$archive")"
  echo "$name-$V" > "$archive"
  if [[ $CARGO_MODE = different && $options = *" --no-verify "* ]]; then echo changed >> "$archive"; fi
  exit 0
fi
[ -n "${CARGO_REGISTRY_TOKEN:-}" ] || { echo "error: no token" >&2; exit 98; }
digest=$(sha256sum "$archive" | cut -d ' ' -f 1)
file="$INDEX_DIR/${name:0:2}/${name:2:2}/$name"
list() {
  mkdir -p "$(dirname "$file")"
  printf '{"name":"%s","vers":"%s","cksum":"%s","yanked":false}\n' "$name" "$V" "$digest" >> "$file"
}
case "$CARGO_MODE" in
  ok|unbuildable) list ;;
  wrong_index) digest=other; list ;;
  late) (sleep 2; list) >/dev/null 2>&1 & ;;
  never) ;;
  exists) list; echo "error: crate $name@$V already exists on crates.io index" >&2; exit 101 ;;
  refused) echo "error: failed to publish to registry: status 403 Forbidden" >&2; exit 101 ;;
esac
STUB
chmod +x "$work/bin/cargo"

failed=0
# Pass the digest between jobs using the same output name as the workflow.
steps() {
  local c digest published
  : > "$work/published-checksums"
  for c in $all; do
    : > "$work/outputs"
    : > "$work/publish-outputs"
    GITHUB_OUTPUT="$work/outputs" env -u CARGO_REGISTRY_TOKEN bash "$here/publish-crates.sh" verify "$c" || return $?
    digest=$(sed -n 's/^checksum=//p' "$work/outputs")
    if [ "$CARGO_MODE" = missing ]; then digest=; fi
    GITHUB_OUTPUT="$work/publish-outputs" VERIFIED_SHA256="$digest" CARGO_REGISTRY_TOKEN=stand-in bash "$here/publish-crates.sh" publish "$c" || return $?
    published=$(sed -n 's/^checksum=//p' "$work/publish-outputs")
    echo "$c=$published" >> "$work/published-checksums"
  done
}
# run <name> <cargo mode> <expected exit> <expected number of cargo calls> [text the output must have]
run() {
  local name=$1 mode=$2 want_exit=$3 want_calls=$4 want_text=${5:-}
  : > "$work/calls"; : > "$work/curl-args"; rm -f "$work/curl-count"
  # The script's temporary files go under a folder of this test, which must be empty again when the steps have ended
  mkdir -p "$work/tmp"
  local out rc calls left
  out=$(export TMPDIR="$work/tmp" PATH="$work/bin:$PATH" CALLS="$work/calls" INDEX_DIR="$work/index" V=9.9.9 CARGO_MODE=$mode REAL_CURL="$real_curl" CURL_COUNT="$work/curl-count" CURL_ARGS="$work/curl-args" \
        VERSION=v9.9.9 CRATES_INDEX="${INDEX_URL:-http://127.0.0.1:$port}" INDEX_WAIT_TRIES="${WAIT_TRIES:-4}" INDEX_WAIT_SECONDS=1
        steps 2>&1)
  rc=$?
  calls=$(wc -l < "$work/calls" | tr -d ' ')
  left=$(ls -A "$work/tmp")
  if [ -n "$left" ]; then
    # One line for the case: not "ok" below as well when the rest is as expected
    echo "FAIL  $name: temporary files are left: $left"; rm -rf "$work/tmp"; failed=1
    return
  fi
  if [ "$rc" = "$want_exit" ] && [ "$calls" = "$want_calls" ] && { [ -z "$want_text" ] || grep -q -F "$want_text" <<< "$out"; }; then
    echo "ok    $name"
  else
    echo "FAIL  $name: exit $rc (want $want_exit), cargo calls $calls (want $want_calls)${want_text:+, text \"$want_text\"}"; echo "$out" | sed 's/^/        /'
    failed=1
  fi
}
reset() { rm -rf "$work/index"/*; }
line() {
  local cksum
  cksum=$(printf '%s-%s\n' "$1" "$2" | sha256sum | cut -d ' ' -f 1)
  mkdir -p "$work/index/he/rm"
  printf '{"name":"%s","vers":"%s","cksum":"%s","yanked":%s}\n' "$1" "$2" "$cksum" "$3" >> "$work/index/he/rm/$1"
}
check_published_checksums() {
  local label=$1 c want got ok=1
  for c in $all; do
    want=$(printf '%s-%s\n' "$c" 9.9.9 | sha256sum | cut -d ' ' -f 1)
    got=$(sed -n "s/^$c=//p" "$work/published-checksums")
    if [ "$got" != "$want" ]; then
      echo "FAIL  $label: $c checksum got '$got', want '$want'"
      ok=0; failed=1
    fi
  done
  [ "$ok" = 1 ] && echo "ok    $label"
}
all="hermet-syntax hermet-config hermet-build hermet-cli"

reset; for c in $all; do line "$c" 9.9.9 false; done
run "all four listed: nothing is built or published" ok 0 0 "hermet-cli 9.9.9 is already on crates.io: passed over."
check_published_checksums "all four listed: published index checksums are emitted"

reset
run "none known to the index (404): four are built and published, in order" ok 0 12 "hermet-cli 9.9.9 is listed"
check_published_checksums "none known to the index: verified checksums are emitted"
order=$(sed -e 's/^cargo package --locked --no-verify/cargo compare/' -e 's/^cargo \([a-z]*\) .*\(hermet-[a-z]*\).*/\1:\2/' "$work/calls" | tr '\n' ' ')
want=""
for crate in $all; do want+="package:$crate compare:$crate publish:$crate "; done
[ "$order" = "$want" ] && echo "ok    each crate is built, then published, in the order of the four" || { echo "FAIL  order: $order"; failed=1; }
if [ "$(grep -c -F -- 'cargo publish --locked --no-verify ' "$work/calls")" -eq 4 ] && [ "$(grep -c -F -- 'cargo package --locked --no-verify ' "$work/calls")" -eq 4 ]; then
  echo "ok    each upload and comparison skips building"
else
  echo "FAIL  expected 4 x cargo package --locked --no-verify and 4 x cargo publish --locked --no-verify:"; sed 's/^/        /' "$work/calls"; failed=1
fi

reset; for c in $all; do line "$c" 0.0.1 false; done
run "another version listed only: four are published" ok 0 12

reset; line hermet-syntax 9.9.9 false; line hermet-config 9.9.9 false
run "stopped half way before: the two left are built and published" ok 0 6 "hermet-config 9.9.9 is already on crates.io: passed over."
check_published_checksums "stopped half way before: index and newly published checksums are emitted"

reset
run "verification output missing: no upload" missing 1 1 "No verified package checksum"
run "different package on the upload runner: no upload" different 1 2 "Nothing uploaded"
run "index checksum differs: the next crate is not published" wrong_index 1 3 "checksum for hermet-syntax"

# The three it needs are on crates.io from another commit, and it does not build against them: it is not uploaded
reset; line hermet-syntax 9.9.9 false; line hermet-config 9.9.9 false; line hermet-build 9.9.9 false
run "a crate that does not build against the published ones: stops, it is not uploaded" unbuildable 101 1
grep -q -F 'cargo publish' "$work/calls" && { echo "FAIL  an upload was made after a failed build:"; sed 's/^/        /' "$work/calls"; failed=1; } || echo "ok    no upload after the failed build"

reset
run "the index lists a version late: the script waits for it" late 0 12 "hermet-cli 9.9.9 is listed"

reset
run "uploaded and never listed: stops after the bounded wait, the next crate is not published" never 1 3 "did not list it after 4 reads"

reset
run "cargo says the version already exists: taken for published" exists 0 12 "the index read before was behind"

# One read of the index fails while a version is waited for (the third read of the run: the first after the first
# upload). It is not the end of the wait: the next read lists the version, and all four are published
reset
CURL_FAIL_FROM=3 run "a read of the index fails during the wait: the wait goes on" ok 0 12 "hermet-cli 9.9.9 is listed"
# Every read of the wait fails: stops after the bounded wait, and says the index could not be read
reset
CURL_FAIL_FROM=3 CURL_FAIL_TO=99 run "the index cannot be read during the whole wait: stops, the next crate is not published" ok 1 3 "did not show it listed in 4 reads, 4 of which failed"
# The index is read but does not list the version, and one of the reads fails (the fourth of the run, the second of the
# wait): the closing message counts the failed reads, whichever read came last
reset
CURL_FAIL_FROM=4 run "one read of the wait fails and the version is never listed: the message says how many reads failed" never 1 3 "did not show it listed in 4 reads, 1 of which failed"
# A wait of no reads at all (INDEX_WAIT_TRIES=0) ends with the script's own message
reset
WAIT_TRIES=0 run "a wait of no reads: the script's own message" ok 1 3 "did not list it after 0 reads"
# Every read of the index is bounded in time
reset
run "four published (for the reads of the index, looked at below)" ok 0 12
if [ -s "$work/curl-args" ] && ! grep -v -e '--connect-timeout 10 --max-time 20 ' "$work/curl-args" | grep -q .; then
  echo "ok    every read of the index has a connect timeout and a time limit"
else
  echo "FAIL  a read of the index without --connect-timeout and --max-time:"; sed 's/^/        /' "$work/curl-args"; failed=1
fi

reset
run "cargo is refused: stops, the next crate is not published" refused 101 3

reset; line hermet-syntax 9.9.9 true
run "a yanked version: stops, nothing is built or published" ok 1 0 "yanked"

reset; line hermet-syntax 9.9.10 false
run "9.9.10 is not taken for 9.9.9" ok 0 12

INDEX_URL="http://127.0.0.1:1" run "the index cannot be reached: stops, nothing is published" ok 1 0 "Could not reach the crates.io index"

# verify does not build while the token is in the environment, whatever the workflow gives it
reset; : > "$work/calls"
out=$(PATH="$work/bin:$PATH" REAL_CURL="$real_curl" CURL_COUNT="$work/curl-count" CURL_ARGS="$work/curl-args" CALLS="$work/calls" INDEX_DIR="$work/index" V=9.9.9 CARGO_MODE=ok VERSION=v9.9.9 CRATES_INDEX="http://127.0.0.1:$port" \
      CARGO_REGISTRY_TOKEN=stand-in bash "$here/publish-crates.sh" verify hermet-syntax 2>&1); rc=$?
if [ "$rc" = 1 ] && [ ! -s "$work/calls" ] && grep -q -F "does not run with CARGO_REGISTRY_TOKEN set" <<< "$out"; then
  echo "ok    verify refuses to build with the token set"
else
  echo "FAIL  verify with the token set: exit $rc"; echo "$out" | sed 's/^/        /'; failed=1
fi
out=$(VERSION=v9.9.9 bash "$here/publish-crates.sh" publish hermet 2>&1); rc=$?
[ "$rc" != 0 ] && grep -q -F "Not one of the four crates: hermet" <<< "$out" && echo "ok    a crate that is not one of the four is refused" || { echo "FAIL  another crate: exit $rc: $out"; failed=1; }

# The workflow runs these steps in this order, and gives the token to the publish steps only
workflow="$here/../workflows/release.yml"
one="$here/../workflows/publish-crate.yml"
job() { awk -v id="$2:" '/^  [a-z_]+:$/ {show=($1==id)} show' "$1"; }
# Compare the entire secrets block so extra credentials and "inherit" fail too.
secrets_block() {
  awk '/^    secrets:/ {show=1; print; next} !/^      / {show=0} show {print}'
}
cargo_secret='    secrets:
      CRATES_IO_PUBLISH_TOKEN: ${{ secrets.CRATES_IO_PUBLISH_TOKEN }}'
website_secret='    secrets:
      WEBSITE_CLOUDFLARE_API_TOKEN: ${{ secrets.WEBSITE_CLOUDFLARE_API_TOKEN }}'
previous=release
for name in syntax config build cli; do
  needs=release
  if [ "$previous" != release ]; then needs="[release, $previous]"; fi
  call=$(job "$workflow" "$name")
  if ! grep -Fxq "    needs: $needs" <<< "$call" ||
     ! grep -Fxq "    uses: ./.github/workflows/publish-crate.yml" <<< "$call" ||
     ! grep -Fxq "      crate: hermet-$name" <<< "$call" ||
     ! grep -Fxq '      version: ${{ needs.release.outputs.version }}' <<< "$call" ||
     [ "$(secrets_block <<< "$call")" != "$cargo_secret" ]; then
    echo "FAIL  release chain at hermet-$name"; failed=1
  fi
  previous=$name
done

checks=$(job "$workflow" checks)
release=$(job "$workflow" release)
attest=$(job "$workflow" attest)
finalize=$(job "$workflow" finalize)
verify=$(job "$one" verify)
publish=$(job "$one" publish)
if grep -Fq 'release-checks.sh package' <<< "$checks" &&
   grep -Fxq '  contents: read' "$workflow" &&
   grep -Fxq '  contents: read' "$one" &&
   grep -Fq 'refs/heads/main' <<< "$checks" &&
   grep -Fxq '    needs: checks' <<< "$release" &&
   grep -Fq 'refs/tags/$VERSION' <<< "$release" &&
   grep -Fq 'gh release create "$VERSION" --draft' <<< "$release" &&
   [ "$(grep -c 'contents: write' "$workflow")" = 2 ] &&
   grep -Fq 'contents: write' <<< "$release" &&
   grep -Fq 'contents: write' <<< "$finalize" &&
   ! grep -Eq 'secrets\.|contents: write|github.token' <<< "$checks$verify" &&
   ! grep -Eq 'cargo |release-checks.sh (package|locks)' <<< "$release" &&
   ! grep -Eq 'actions/(cache|download-artifact)|contents: write|id-token: write|attestations: write' "$one" &&
   [ "$(grep -c 'persist-credentials: false' "$one")" = 2 ] &&
   grep -Fq 'checksum: ${{ steps.package.outputs.checksum }}' <<< "$verify" &&
   grep -Fq 'publish-crates.sh verify "$CRATE"' <<< "$verify" &&
   grep -Fxq '    needs: verify' <<< "$publish" &&
   grep -Fq 'VERIFIED_SHA256: ${{ needs.verify.outputs.checksum }}' <<< "$publish" &&
   grep -Fq 'checksum: ${{ steps.publish.outputs.checksum }}' <<< "$publish" &&
   grep -Fq 'value: ${{ jobs.publish.outputs.checksum }}' "$one" &&
   [ "$(grep -c 'secrets\.' "$one")" = 1 ] &&
   grep -Fq 'publish-crates.sh publish "$CRATE"' <<< "$publish"; then
  echo "ok    separate runners for builds, tagging and uploads"
else
  echo "FAIL  check the release jobs, permissions and checksum handoff"; failed=1
fi

concurrency_block=$(awk '/^concurrency:$/ {show=1; print; next} /^[^ ]/ {show=0} show {print}' "$workflow")
if grep -Fxq 'concurrency:' <<< "$concurrency_block" &&
   grep -Fq 'group:' <<< "$concurrency_block" &&
   grep -Fxq '  cancel-in-progress: false' <<< "$concurrency_block"; then
  echo "ok    release workflow serializes manual runs with cancel-in-progress: false"
else
  echo "FAIL  check top-level concurrency block in release.yml"; failed=1
fi

if grep -Fxq '    needs: [release, syntax, config, build, cli, smoke]' <<< "$attest" &&
   grep -Fq 'contents: read' <<< "$attest" &&
   grep -Fq 'id-token: write' <<< "$attest" &&
   grep -Fq 'attestations: write' <<< "$attest" &&
   [ "$(grep -c 'id-token: write' "$workflow")" = 1 ] &&
   [ "$(grep -c 'attestations: write' "$workflow")" = 1 ] &&
   ! grep -Eq 'contents: write|secrets\.|CARGO_REGISTRY_TOKEN' <<< "$attest" &&
   grep -Fq 'persist-credentials: false' <<< "$attest" &&
   grep -Fq 'cargo package --locked --no-verify' <<< "$attest" &&
   grep -Fq 'needs.syntax.outputs.checksum' <<< "$attest" &&
   grep -Fq 'needs.config.outputs.checksum' <<< "$attest" &&
   grep -Fq 'needs.build.outputs.checksum' <<< "$attest" &&
   grep -Fq 'needs.cli.outputs.checksum' <<< "$attest" &&
   grep -Fq 'dist/SHA256SUMS' <<< "$attest" &&
   grep -Eq 'uses: actions/attest-build-provenance@[0-9a-f]{40}' <<< "$attest"; then
  echo "ok    attest job scopes OIDC and attestation permissions and verifies crate checksums"
else
  echo "FAIL  check attest job permissions, checksum verification and provenance step"; failed=1
fi

if grep -Fxq '    needs: [release, smoke, attest]' <<< "$finalize" &&
   grep -Fq 'contents: write' <<< "$finalize" &&
   ! grep -Eq 'id-token: write|attestations: write|secrets\.|CARGO_REGISTRY_TOKEN' <<< "$finalize" &&
   grep -Fq 'gh release upload "$VERSION" dist/SHA256SUMS' <<< "$finalize" &&
   grep -Fq 'gh release edit "$VERSION" --draft=false' <<< "$finalize"; then
  echo "ok    finalize job attaches SHA256SUMS and publishes the draft release after attest"
else
  echo "FAIL  check finalize job ordering, permissions and release commands"; failed=1
fi

# Each caller passes its one secret by name and each callee requires it.
# Deployment branch policies themselves are configured in GitHub Settings.
website="$here/../workflows/website.yml"
deploy=$(job "$website" deploy)
plan=$(job "$website" plan)
if grep -Fq 'REF: ${{ github.ref }}' <<< "$plan" &&
   grep -Fq 'if [ "$REF" != refs/heads/main ]; then' <<< "$plan" &&
   grep -Fq "needs.plan.result == 'success'" <<< "$deploy"; then
  echo "ok    website deployment requires the exact main branch checked in the plan"
else
  echo "FAIL  check the website plan and deploy branch checks"; failed=1
fi

site_call=$(job "$workflow" website)
if grep -Fxq '    uses: ./.github/workflows/website.yml' <<< "$site_call" &&
   [ "$(secrets_block <<< "$site_call")" = "$website_secret" ] &&
   [ "$(job "$one" workflow_call | secrets_block)" = '    secrets:
      CRATES_IO_PUBLISH_TOKEN:
        required: true' ] &&
   [ "$(job "$website" workflow_call | secrets_block)" = '    secrets:
      WEBSITE_CLOUDFLARE_API_TOKEN:
        required: true' ] &&
   grep -Fq "github.event_name == 'workflow_dispatch'" <<< "$deploy" &&
   grep -Fq "github.event_name == 'workflow_dispatch'" <<< "$publish"; then
  echo "ok    reusable workflows require and receive only their named secret on dispatch"
else
  echo "FAIL  check the reusable workflow secrets and triggers"; failed=1
fi

check_environment() {
  local file=$1 id=$2 environment=$3 mapping=$4 expected_refs=$5 body
  body=$(job "$file" "$id")
  if [ "$(grep -c '^    environment:' "$file")" = 1 ] &&
     [ "$(grep -Ec 'secrets(\.|\[)' "$file")" = "$expected_refs" ] &&
     grep -Fq "github.ref == 'refs/heads/main'" <<< "$body" &&
     grep -Fxq "    environment: $environment" <<< "$body" &&
     grep -Fxq "          $mapping" <<< "$body"; then
    echo "ok    $id on main uses $environment"
  else
    echo "FAIL  check the environment and token mapping for $id in $file"; failed=1
  fi
}
cargo_mapping='CARGO_REGISTRY_TOKEN: ${{ secrets.CRATES_IO_PUBLISH_TOKEN }}'
# Release has the pre-tag check and five named forwards. Each callee has one use.
check_environment "$workflow" release crates-io "$cargo_mapping" 6
check_environment "$one" publish crates-io "$cargo_mapping" 1
check_environment "$website" deploy website-production 'CLOUDFLARE_API_TOKEN: ${{ secrets.WEBSITE_CLOUDFLARE_API_TOKEN }}' 1

# Re-running a failed smoke check must leave the release in draft and unblock the website only after finalize.
smoke=$(job "$workflow" smoke)
fresh="$here/../workflows/fresh-sites.yml"
if grep -qFx '    needs: [release, cli]' <<< "$smoke" &&
   grep -qFx '    permissions: {}' <<< "$smoke" &&
   grep -qFx '    uses: ./.github/workflows/fresh-sites.yml' <<< "$smoke" &&
   grep -qFx '      version: ${{ needs.release.outputs.version }}' <<< "$smoke" &&
   grep -qFx 'permissions: {}' "$fresh" &&
   grep -qFx '  schedule:' "$fresh" &&
   grep -qF 'cargo install hermet-cli' "$fresh" &&
   ! grep -Eq 'secrets|actions/checkout|actions/cache|--hermet-path|publish-crates\.sh' <<< "$smoke$(cat "$fresh")" &&
   grep -qFx '    needs: finalize' <<< "$site_call"; then
  echo "ok    the published CLI is checked on a fresh runner before attest, finalize and website"
else
  echo "FAIL  check the smoke job isolation and the order cli -> smoke -> attest -> finalize -> website"; failed=1
fi

exit $failed
