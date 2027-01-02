//! What `hermet --help` and `hermet <command> --help` print. `hermet --help` is the list of the commands; the options and
//! the details of one are in its own help. A mistake in the arguments prints the message and one line that names the help
//! to read ([`hint`]), so that the message stays in sight.

/// `hermet --help`: the commands, one line each.
pub(crate) const COMMANDS: &str = r#"Usage: hermet <command> [options]

Create and update a site
  new            Create a project
  update         Move the site to the version of this hermet
  agents         Print the notes for AI coding agents

Develop
  dev            Build the site and serve it on this machine
  check          Check the site
  check-public   Check the finished HTML and _headers
  build          Build one mode, without a Cloudflare token

Deploy and operate
  deploy         Build and deploy to Cloudflare
  preview        Build a branch and show it at an address of its own
  secret put     Set a secret on the Worker
  session-key    Add or remove a key that signs session cookies
  d1 migrate     Apply SQL files to a D1 database

Options
  -h, --help     Print this list, or the help of a command
  -V, --version  Print the version of hermet, then the workerd and the
                 worker-build pinned in it (not read from the executables that
                 run: HERMET_WORKERD_BIN or the build command can change those)

Exit codes: 0 no problems, 1 problems found, 2 invalid arguments and the like

Run "hermet <command> --help" for the options of a command."#;

/// The help of each command, by its words. A command comes before the longer ones that start with the same word.
const TOPICS: [(&str, &str); 19] = [
    ("new", NEW),
    ("update", UPDATE),
    ("agents", AGENTS),
    ("dev", DEV),
    ("dev d1", DEV_DATA),
    ("dev kv", DEV_DATA),
    ("dev r2", DEV_DATA),
    ("dev cron", DEV_DATA),
    ("dev queue", DEV_DATA),
    ("dev email", DEV_DATA),
    ("dev exec", DEV_EXEC),
    ("check", CHECK),
    ("check-public", CHECK_PUBLIC),
    ("build", BUILD),
    ("deploy", DEPLOY),
    ("preview", PREVIEW),
    ("secret put", SECRET_PUT),
    ("session-key", SESSION_KEY),
    ("d1 migrate", D1_MIGRATE),
];

/// The command `args` start with: by its two words, or by the first alone (`hermet secret` is `secret put`).
fn topic(args: &[String]) -> Option<&'static (&'static str, &'static str)> {
    let first = args.first()?;
    let both = args.get(1).map(|second| format!("{first} {second}"));
    TOPICS
        .iter()
        .find(|(name, _)| both.as_deref() == Some(*name))
        .or_else(|| {
            TOPICS
                .iter()
                .find(|(name, _)| name.split(' ').next() == Some(first.as_str()))
        })
}

/// The help of the command, when the arguments ask for it (`--help` or `-h`, not after a `--`). The command is then not
/// run, whatever else is given. In the commands that take a key or a value of the site (`hermet dev kv`), `-h` can be
/// that value, so it counts only where the first one would be.
pub(crate) fn asked(args: &[String]) -> Option<&'static str> {
    let (name, text) = topic(args)?;
    let own: Vec<&str> = args
        .iter()
        .map(String::as_str)
        .take_while(|arg| *arg != "--")
        .collect();
    let short = if name.starts_with("dev ") {
        own.get(2) == Some(&"-h")
    } else {
        own.contains(&"-h")
    };
    (short || own.contains(&"--help")).then_some(*text)
}

/// The line after the message of a mistake in the arguments: which help to read.
pub(crate) fn hint(args: &[String]) -> String {
    match topic(args) {
        Some((name, _)) => format!("Run \"hermet {name} --help\" for its options."),
        None => "Run \"hermet --help\" for the list of commands.".to_string(),
    }
}

const NEW: &str = r#"Usage: hermet new <project> [options]

Create a Hermet project: the smallest site that runs (one page at / that says
"Hello, Hermet!", with its layout and CSS), with the notes for AI coding agents
in AGENTS.md.

  hermet new my-site    A new folder my-site, with the project my-site in it
  hermet new .          The project in the current folder, named after it. For
                        example, after mkdir my-site && cd my-site && git init

What the current folder holds (.git/, files of yours) is left as it is, and no
file is written over: when a path the project writes is taken, the command names
it and writes nothing.

Options:
  --template <name>     Start from other files (see below)
  --hermet-path <path>  Use the Hermet repository at this path

Templates, written once. The project is yours to change afterwards, like any
other:
  blog  an HTML home page, and a blog of Markdown posts at /blog/: the .md files
        of content/blog/, in a page of the site's own
  docs  a documentation site of Markdown pages: the .md files of content/,
        served at /, in Hermet's standard layout
  i18n  a site in English and Japanese: the .md files of content/en/ and
        content/ja/, at /… and /ja/…, in a page with its words in each language
  todo  one page with a list of tasks, a Client Island: add a task and mark it
        done, in the browser's memory"#;

const UPDATE: &str = r#"Usage: hermet update [options]

Move the site to the version of this hermet. Read the release notes, then run
hermet check --full, which compiles the code with the new version.

Options:
  --plan          Show the lines and write nothing (or --dry-run)
  --dir <folder>  Site folder (default: the current folder)

Dependencies: in every Cargo.toml of the site (the packages of its workspace and
the workspace's root), the dependencies on Hermet are set to what hermet new of
this version writes (the tag of hermet, hermet-build and hermet-config, the
commit of worker). All of them or none: a dependency that is not as hermet new
wrote it (a path, a branch, a commit, another repository) or is at a newer tag
is named, and nothing is written. Calls no network and builds nothing;
Cargo.lock follows at the next build.

Code: not touched, except for the entry point Renderer, which is now
SharedRenderer. A src/lib.rs as hermet new wrote it gets the new name, and in
any other file the lines to change are printed.

Notes for AI coding agents (hermet agents): the ones in the files under the site
folder are replaced with the ones of this hermet. Notes whose text was changed
are named and kept as they are."#;

const AGENTS: &str = r#"Usage: hermet agents

Print the notes for AI coding agents that work on a Hermet site: the rules that
differ from other frameworks, the commands, and where the whole guide is.
hermet new writes the same text to AGENTS.md.

Writes no file. Send it where the site keeps such notes:
  hermet agents > AGENTS.md
  hermet agents >> CLAUDE.md"#;

const CHECK: &str = r#"Usage: hermet check [options]

Check the site. Its own code is not compiled without --full.

Options:
  --mode <name>          Check this mode, and that hermet deploy can deploy it
  --deploy               Also check that hermet deploy can deploy it
  --full                 Also build the site's code afterwards (cargo build, a
                         debug build for wasm32), also when the checks found
                         problems
  --format <text|json>   Output format (default: text)
  --dir <folder>         Site folder (default: the current folder)

Without --mode, every mode of cloudflare.rs is evaluated and the site-wide
checks run on default. --env is another name for --mode.

The site's configuration is cloudflare.rs at the site root, and only that file:
every command stops before anything else (config.missing) when it is not there,
and (config.wrangler_file) when wrangler.toml, wrangler.json or wrangler.jsonc
is next to it. Diagnostics name cloudflare.rs and the mode, and the
configuration checks have config.* codes. In --format json the name of the mode
is in the env field."#;

const CHECK_PUBLIC: &str = r#"Usage: hermet check-public [<public folder>]

Check the finished HTML and _headers of the public folder (default:
.hermet/public) as static generation does before it publishes them: the CSP and
its hashes, the files a page refers to, the limits of _headers.

A link on a page of the folder to an id that the linked page of the folder does
not have (/guide/setup/#instal) is a warning (public.fragment): it is printed,
and the check passes. hermet build, hermet dev and hermet deploy print it too."#;

const BUILD: &str = r#"Usage: hermet build [options]

Run the checks of check --deploy and the build (worker-build, or static
generation) for one mode, and write the build record
(.hermet/build-record.json). Needs no Cloudflare token and calls no API.
Deploy the result with hermet deploy --no-build --mode <name>.

Options:
  --mode <name>   Mode to build (default: "default")
  --dir <folder>  Site folder (default: the current folder)

Manifest: before the record is written, the built Worker is started once in
workerd (as hermet dev runs it) and its Shared Renderer is asked whether it
completed its manifest. A manifest that stops (a route declared twice, …) stops
the build, with its message. Only the Shared Renderer runs, with no storage, no
secrets and no network; the middleware, Loads, forms and APIs are not called.
The builds of hermet deploy and hermet dev check it in the same way.

Wrangler: the Worker build also writes that mode's configuration for Wrangler,
.hermet/wrangler/<name>.json. To run the site locally, pass it to Wrangler in
the site folder:
  npx wrangler dev --config .hermet/wrangler/<name>.json
Wrangler rebuilds with the hermet build --mode <name> written in that file."#;

const DEV: &str = r#"Usage: hermet dev [options]
       hermet dev exec [options] -- <command> [args...]
       hermet dev d1|kv|r2|cron|queue|email ...

Build one mode for development and serve it on this machine with workerd alone,
at http://127.0.0.1:8787: no Node.js, no Wrangler, nothing sent to
Cloudflare. While it runs, hermet dev d1, kv, r2, cron, queue and email work
with its local data and handlers (hermet dev d1 --help). hermet dev exec runs
one command, such as a test, against the site and stops it (hermet dev exec
--help).

Options:
  --mode <name>             Mode to build and serve (default: "default")
  --port <n>                Port to serve on (default: 8787)
  --fresh                   Empty the local data first
  --no-build                Use the build in place. Also turns watching off
  --no-watch                Do not build again when a file changes
  --watch <path>            Also watch this path. May be repeated
  --allow-host <name>       Also answer requests for this host name (a name in
                            the hosts file, a tunnel). May be repeated
  --access-email <address>  Let every request in as this person where
                            cloudflare_access is required
  --dir <folder>            Site folder (default: the current folder)

Build: the checks and steps of hermet build, with a Worker that is not optimized
(worker-build --dev), which hermet deploy --no-build does not take. To run the
Worker a deploy sends: hermet build, then hermet dev --no-build. A build command
the site names in Cargo.toml is run as it is.

Changes: a change in the site folder (or under a --watch path) is built. The
version from before answers meanwhile, a build that passes is served in its
place, a build that fails leaves it. The page open in the browser loads again by
itself when a new build is served (a script that hermet dev adds to the page;
not with --no-watch or --no-build).

Local data: public files, each D1, KV and R2 binding, and the Shared Renderer's
cache and purge are local stand-ins. Their data stays in
.hermet/dev/<name>/state. The files of db/migrations/<BINDING> not applied yet
are applied to the local database. Local secret values come from .dev.vars
(NAME=value lines) in the site folder. The pages of static generation are served
as public files (with _headers and _redirects).

Cron triggers: not fired on their schedule. hermet dev cron runs the scheduled
job once.

Queues: kept in memory. A queue the site receives from is delivered to it
without waiting, a retry is delivered again at once, and each delivery is
printed. hermet dev queue puts one message in by hand.

Incoming email: none arrives here. hermet dev email hands one message to the
site's handler. What the handler forwards or replies is printed, not sent.
Workers AI: no model is called and nothing is billed. A call is answered from
the site's dev/ai.json, and fails when no answer there fits it.

Cloudflare Images: no image is resized. An image route answers every width with
the original.

Durable Objects: the classes run in the same local Worker, and their objects are
kept with the local storage. A class declared as renamed or deleted is not
renamed or deleted here: that is done at Cloudflare, by hermet deploy.

Host names: requests are answered for localhost, 127.0.0.1 and [::1] only;
another host name gets 403.

Cloudflare Access: pages, forms and APIs with cloudflare_access answer 403 here
without --access-email. With it, a stand-in for Cloudflare Access signs the
token, with a key made in memory for the run, and the Worker checks it as it
checks a real one.

workerd: the pinned version, downloaded once to the cache folder and checked by
SHA-256, or the executable named by HERMET_WORKERD_BIN."#;

const DEV_EXEC: &str = r#"Usage: hermet dev exec [options] -- <command> [args...]

Build and serve the site as hermet dev does, run the command once the site
answers, stop the site, and end with the command's exit status. For a test that
needs the site running:

  hermet dev exec --mode local --fresh -- cargo test --test e2e -- --ignored

Options:
  --mode <name>             Mode to build and serve (default: "default")
  --port <n>                Port to serve on (default: a free one)
  --fresh                   Empty the local data first
  --no-build                Use the build in place
  --allow-host <name>       As in hermet dev
  --access-email <address>  As in hermet dev
  --dir <folder>            Site folder (default: the current folder)

The command runs in the current folder, with these variables:
  HERMET_DEV_URL            Address of the site, with its base path if it
                            has one (http://127.0.0.1:<port>)
  HERMET_MODE               The mode
hermet dev d1, kv, r2, cron, queue and email reach the site from it, with the
same --mode.

Exit status: the command's. If the site does not build or start, the command is
not run and the status is 1. 127 when the command cannot be started, and 130 or
143 when hermet dev exec is stopped by Ctrl-C or SIGTERM, which stops the
command and the site.

Log: what the site logs goes to .hermet/dev/<name>/exec.log. The end of it is
printed when the command fails.

Changes: files are not watched. The command sees one version of the site."#;

const DEV_DATA: &str = r#"Usage: hermet dev d1 <BINDING> <SQL> [options]
       hermet dev d1 <BINDING> --file <file> [options]
       hermet dev kv <BINDING> get <key> [options]
       hermet dev kv <BINDING> put <key> <value> [--ttl <seconds>] [options]
       hermet dev kv <BINDING> put <key> --path <file> [--ttl <seconds>]
                     [options]
       hermet dev kv <BINDING> delete <key> [options]
       hermet dev kv <BINDING> list [--prefix <p>] [options]
       hermet dev r2 <BINDING> get <key> [options]
       hermet dev r2 <BINDING> put <key> --path <file> [--content-type <type>]
                     [options]
       hermet dev r2 <BINDING> delete <key> [options]
       hermet dev r2 <BINDING> list [--prefix <p>] [options]
       hermet dev cron [--cron <expression>] [options]
       hermet dev queue <CONSUMER> '<JSON>' [options]
       hermet dev email <file> --from <address> --to <address> [options]

Work with the local data of the hermet dev that is running, never Cloudflare's.
Fails when no hermet dev of that mode is running.

Options:
  --mode <name>   Mode of the running hermet dev (default: "default")
  --dir <folder>  Site folder (default: the current folder)

d1: prints the result as JSON. --file runs every statement of an SQL file or
none.

kv, r2: get prints the value as stored (no newline added), list prints the keys
as JSON. An empty key is refused (in kv, also . and ..).

cron: runs the scheduled job once as a cron trigger of that mode would. --cron
names which, when the mode has several.

queue: puts one message into the queue of a consumer (a triggers::queue name of
that mode) and waits until it is finished. Exit code 0 when the consumer
finished it, 1 when it was moved to the dead letter queue or dropped.

email: hands one email to the site's handler of incoming email
(App::incoming_email). The file is the whole message as it is sent (headers, an
empty line, body). --from and --to are the envelope's addresses, which the
headers do not have to match; an empty --from is a notice of a server. Exit code
0 when the site accepted it, 1 when it rejected it or failed. Run it twice to
see what a message that arrives again does.

Put -- before SQL or a value that starts with --.

hermet dev leaves the way in (.hermet/dev/<name>/admin.json: an HTTPS port on
127.0.0.1, a certificate and a token, for this user only) while it runs.
After upgrading, stop and restart hermet dev with the same CLI."#;

macro_rules! with_auth {
    ($command:literal) => {
        concat!(
            $command,
            r#"

Cloudflare API token (choose one):
  CLOUDFLARE_API_TOKEN    Environment variable (default)
  --token-prompt          Read the terminal without echo. Leave stdin alone.
  --token-helper <path>   Run a trusted executable outside the site by absolute
                          path, in its own folder. Print only the token, close
                          stdout and exit within 10 seconds.

Both options request the token after local checks. Unset CLOUDFLARE_API_TOKEN
and CF_API_TOKEN first. The account comes from Config::account_id, then
CLOUDFLARE_ACCOUNT_ID, then the single account visible to the token."#
        )
    };
}

const DEPLOY: &str = with_auth!(
    r#"Usage: hermet deploy [options]

Run the checks of check --deploy, build, and deploy the Worker of one mode
through the Cloudflare REST API.

Options:
  --mode <name>   Mode to deploy (default: "default")
  --no-build      Deploy the build in place (for separate build and deploy jobs)
  --dir <folder>  Site folder (default: the current folder)

--no-build: skips the build and static generation and deploys the existing
artifacts (the folder of main and .hermet/public) after the same checks. They
must be what hermet build (or a deploy that built) left: the build record must
be there and match the mode, its configuration, the Worker's files and the
public files, or no API is called. This still evaluates cloudflare.rs.

With --token-prompt or --token-helper, the build and artifact checks finish
before the account is chosen. With an environment token and a build, the
account is chosen before the build.

Durable Objects: the classes are created, renamed and deleted by Cloudflare from
what cloudflare.rs declares (Worker::exports). The deploy prints what was done
as soon as the Worker is uploaded, also when a later step fails. A deletion
removes the class's objects and their data.

Session keys: when the manifest uses App::sessions, a Worker without a key
gets HERMET_SESSION_KEY_1 with the upload (32 random bytes made here).
Earlier builds that do not report session use also get a key. A Worker
that has one keeps it, even when the site stops using sessions."#
);

const PREVIEW: &str = with_auth!(
    r#"Usage: hermet preview [options]
       hermet preview list [options]
       hermet preview delete --name <name> [options]

Build the site and put it at an address of its own on Cloudflare (a Worker
Preview), or update the one that is there. What production serves does not
change.

Options:
  --name <name>   Name of the Preview (default: the Git branch)
  --dir <folder>  Site folder (default: the current folder)

Previews are made from the mode default. A site with D1, KV, R2, queues, Rate
Limiting, email or vars says in cloudflare.rs (Site::preview) what its Previews
use instead. Before anything is sent, this is compared with what production has
now, and nothing may be shared. Migrations are applied separately, with hermet
d1 migrate <BINDING> --preview. Secrets are set with hermet secret put <KEY>
--preview.

Addresses: a domain for Previews (.preview_domain), workers.dev
(.preview_urls(true)), or both. This command reads which are on and changes
neither. Anyone who knows an address can open it, unless Cloudflare Access
protects its host.

delete: removes the Preview and its deployments. Storage stays."#
);

const SECRET_PUT: &str = with_auth!(
    r#"Usage: hermet secret put <KEY> [options]
       hermet secret put <KEY> --preview [--name <name>] [options]

Set one secret on the Worker of one mode, or for Previews. The value is read
from standard input. For a mode, deploy first.

Options:
  --mode <name>   Mode of the Worker (default: "default")
  --preview       For the Previews made from now on. Production does not get it
  --name <name>   With --preview: for the one Preview of this name only
  --dir <folder>  Site folder (default: the current folder)

--preview: every Preview made later starts with the secret, whatever branch it
is of, and the code of that branch can read it. The Previews that exist do not
change. Use a value made for testing, not production's.

The names of Hermet's session keys (HERMET_SESSION_KEY_<number>) are refused:
those are made by deploy and session-key add."#
);

const SESSION_KEY: &str = with_auth!(
    r#"Usage: hermet session-key add [options]
       hermet session-key remove <number> [options]

Change the key used to sign session cookies. No manual deploy is needed.
Changes can take time to reach all locations and active Durable Objects.

Options:
  --mode <name>   Mode of the Worker (default: "default")
  --dir <folder>  Site folder (default: the current folder)

add: makes the key of the next number (a secret, HERMET_SESSION_KEY_<number>)
and sets it on the Worker, which signs new sessions with its highest-numbered
key from then on and still accepts the cookies signed with the others: nobody is
logged out. This also works for a first key, though a site without sessions
does not need one.

remove: the new Worker version stops accepting cookies signed with the removed
key. To remove the key used for new sessions, add the next one first.

Check this Worker's preview URLs in Cloudflare before rotating keys and after
removing one. Older versions keep their keys. To disable previews, set
.preview_urls(false) in cloudflare.rs and run hermet deploy for the same mode."#
);

const D1_MIGRATE: &str = with_auth!(
    r#"Usage: hermet d1 migrate <BINDING> [options]

Apply the numbered SQL files that are not applied yet to the D1 database that
cloudflare.rs binds to <BINDING> in one mode, in order. The database must exist
(Hermet does not create D1 databases).

Options:
  --mode <name>    Mode whose database is used (default: "default")
  --preview        Use the database for Previews (Site::preview in
                   cloudflare.rs). Stops if production has it now
  --from <folder>  Folder of the SQL files (default: db/migrations/<BINDING>)
  --plan           Show the database and the files not applied yet, and write
                   nothing (or --dry-run)
  --check          --plan with an exit code: 1 while a file is not applied (for
                   a deploy job to stop on)
  --mark-applied   Record the files as applied without running them (see below).
                   With --plan, show the comparison only
  --dir <folder>   Site folder (default: the current folder)

--check and --mark-applied cannot be used together, nor can --mode and
--preview.

Records: each file and its record in the table hermet_d1_migrations go in one
batch, so a file that fails leaves neither. A recorded file whose content
changed stops everything.

--mark-applied: for a database whose tables were made from the same SQL some
other way. It is also the way onto a database with Wrangler's history and none
of Hermet's, where the other forms stop. Before anything is recorded, the files
are compared with the database:
  - Every CREATE TABLE and CREATE INDEX of the files must be the same in the
    database, and every view, trigger and virtual table there under its name, or
    nothing is recorded.
  - What a later statement drops must be gone.
  - A table a later statement alters must be there with the columns it adds,
    without the ones it drops.
  - A table whose foreign keys name what a later statement renames is compared
    under the new names.
  - Rows, and changes to a table that no file makes, are not checked."#
);

#[cfg(test)]
mod tests {
    use super::*;

    fn args(line: &str) -> Vec<String> {
        line.split_whitespace().map(str::to_string).collect()
    }

    /// The list and the helps are kept together: each command of the list has a help, each help is short enough for a
    /// terminal of 80 columns, and a template that is added is named.
    #[test]
    fn every_command_has_its_help() {
        let listed: Vec<&str> = COMMANDS
            .lines()
            .filter_map(|line| line.strip_prefix("  "))
            .filter(|line| !line.starts_with([' ', '-']))
            .map(|line| line.split("  ").next().unwrap())
            .collect();
        assert_eq!(listed.len(), 12, "{listed:?}");
        for name in &listed {
            assert!(
                asked(&args(&format!("{name} --help")))
                    .is_some_and(|text| text.starts_with(&format!("Usage: hermet {name}"))),
                "{name}"
            );
        }
        for (name, text) in TOPICS.iter().chain([&("--help", COMMANDS)]) {
            assert!(
                name.starts_with("dev ") || *name == "--help" || listed.contains(name),
                "{name}"
            );
            for line in text.lines() {
                assert!(line.chars().count() <= 80, "{name}: {line}");
            }
        }
        for template in &crate::new::TEMPLATES {
            assert!(
                NEW.contains(&format!("\n  {}  ", template.name)),
                "{}",
                template.name
            );
        }
    }

    #[test]
    fn only_remote_commands_offer_token_input() {
        for (command, help) in TOPICS {
            let remote = matches!(
                command,
                "deploy" | "preview" | "d1 migrate" | "secret put" | "session-key"
            );
            for option in ["--token-prompt", "--token-helper"] {
                assert_eq!(help.contains(option), remote, "{command}: {option}");
            }
        }
    }

    #[test]
    fn help_is_asked_for_by_a_flag_and_not_by_a_value() {
        for line in [
            "deploy --help",
            "deploy --mode preview --help",
            "deploy -h",
            "new my-site -h",
        ] {
            assert!(asked(&args(line)).is_some(), "{line}");
        }
        assert_eq!(asked(&args("secret --help")), Some(SECRET_PUT));
        assert_eq!(asked(&args("dev --help")), Some(DEV));
        assert_eq!(asked(&args("dev kv -h")), Some(DEV_DATA));
        assert_eq!(asked(&args("dev exec --help")), Some(DEV_EXEC));
        // A value of the site's own
        for line in [
            "dev kv SESSIONS put key -h",
            "dev kv SESSIONS put key -- --help",
            "dev exec -- cargo test --help",
            "deploy",
            "no-such --help",
        ] {
            assert_eq!(asked(&args(line)), None, "{line}");
        }
        assert_eq!(
            hint(&args("d1 apply")),
            "Run \"hermet d1 migrate --help\" for its options."
        );
        assert_eq!(
            hint(&args("dev queue NOTIFY")),
            "Run \"hermet dev queue --help\" for its options."
        );
        assert_eq!(
            hint(&args("dev --prot 1")),
            "Run \"hermet dev --help\" for its options."
        );
        assert_eq!(
            hint(&args("chek")),
            "Run \"hermet --help\" for the list of commands."
        );
    }
}
