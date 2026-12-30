# APIs for programs

Three POST APIs for programs outside the browser, made with `ProgramApi`. The manifest ([src/manifest.rs](src/manifest.rs))
says who may call each one, which request headers its handler reads, which status codes it answers with and how large the
body may be.

| Path | Who may call it | What it shows |
|---|---|---|
| `/api/jobs` ([src/jobs.rs](src/jobs.rs)) | customers, each with a key whose hash is in D1 (`Callers::checked`) | 202 without a body, errors as JSON, an `Idempotency-Key` header, a body of up to 256 KiB |
| `/api/status` ([src/status.rs](src/status.rs)) | who has the token in the secret `STATUS_TOKEN` (`Callers::bearer`) | a token that is being changed (`.or`), a limit per client |
| `/mcp` ([src/mcp.rs](src/mcp.rs)) | any program (`Callers::anyone`) | a small server for the Model Context Protocol: headers compared with the body, errors with 400 or 404 and a JSON-RPC body. It was not tried with a client of the protocol |

To run it, write a token of your own to `.dev.vars` and start `hermet dev`:

```sh
printf 'STATUS_TOKEN=a-long-random-value\n' > .dev.vars
hermet dev
curl http://localhost:8787/api/status -H 'Authorization: Bearer a-long-random-value' -H 'Content-Type: application/json' -d '{}'
```

`tests/local.py` calls the three routes on `hermet dev`:

```sh
printf 'STATUS_TOKEN=status-new\nSTATUS_TOKEN_OLD=status-old\n' > .dev.vars
hermet build
sh ../../scripts/with-hermet-dev.sh 8815 / default python3 tests/local.py 8815
```

The sample is not deployed: its database is a local one.
