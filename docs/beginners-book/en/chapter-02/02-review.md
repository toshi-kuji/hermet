## Chapter 2 review — Where will you start tomorrow?

When you shut your laptop and open a fresh terminal the next day, which pieces of Chapter 2 remain on disk and which need to be started again? This review summarizes persistent files, next-day resume steps, comprehension questions, and key terms.

### Persistent files vs. stopped processes

Figure 2-16 shows the core directory layout preserved on disk:

```text
bookshop
├── hermet
│   └── crates
└── hidamari
    ├── Cargo.toml
    ├── cloudflare.rs
    └── src
```

Figure 2-16  Files and folders you can still work with tomorrow

- `hermet`: Local Hermet checkout (enter here to verify the pinned commit).
- `hidamari`: Hidamari Books project (enter here to edit, run checks, and start the local server).
- Your files, installed Rust toolchain, `hermet` CLI, and `target` build cache persist across sessions, whereas a stopped local server must be started again with `hermet dev`.

### Three lines to resume work

In a fresh terminal, return to your project with:

```sh
cd ~
cd bookshop
cd hidamari
```

Verify `Cargo.toml` and `src` with `pwd` and `ls`, then open `hidamari` in your editor. You do not need to reinstall Rust or re-clone Hermet, and because `target` retains compiled artifacts, subsequent `hermet check --full` runs finish much faster.

### Check your understanding

1. In a new terminal, which two commands show your working folder and its contents?
2. Does seeing a version number from `rustc --version` prove the Wasm target is installed?
3. In which folder—and with which command—do you verify that your checkout matches the book’s commit?
4. Your working folder is `bookshop` and you already created `hidamari` yesterday. Do you need to run `hermet new` again?
5. After `hermet check --full` passes, what must you run to open the bookstore page in a browser?
6. `hermet dev` fails with a port-in-use error. Are your files corrupted? What should you check first, and when does `--port` solve the issue?

### Answers and explanations

#### 1. Checking location and contents with `pwd` and `ls`

`pwd` prints the current working folder and `ls` lists its entries. If a file appears missing, run both before recreating anything.

#### 2. Verifying targets separately

Compiler installation and Wasm target installation are separate checks. Run `rustup target list --installed` and confirm `wasm32-unknown-unknown` appears alongside your host target.

#### 3. Running `git rev-parse HEAD` inside `hermet`

Move into `bookshop/hermet`, run `git rev-parse HEAD`, and compare the output against the full commit ID you saved in Section 2-5.

#### 4. Moving into the existing project

Do not run `hermet new` again. Run `cd hidamari` and verify that `Cargo.toml` and `cloudflare.rs` are present.

#### 5. Starting `hermet dev`

Run `hermet dev` inside `bookshop/hidamari` and open the `Ready:` URL in Chrome. Not returning to the shell prompt while running is expected, and stopping the server leaves already-rendered HTML visible in the browser.

#### 6. Distinguishing port conflicts from duplicate servers

Your files are intact. First check other terminals for an active `hermet dev` for the same project; if found, use its `Ready:` URL (passing `--port` for the same project triggers `already running`).

Passing `--port` resolves the error when a *different* program holds port `8787`; update the port in your browser URL to match.

### Key terms

#### Finding your way in the terminal

| First seen | Term | Summary |
|---|---|---|
| 2-1 | Terminal | Text interface for entering commands and reading output |
| 2-1 | Command | Instruction entered to execute a task |
| 2-1 | Working folder | Current reference directory for terminal commands |
| 2-1 | Home folder | Personal directory assigned to each user account |
| 2-1 | Directory | Synonymous with folder |

#### Getting Rust and Wasm ready

| First seen | Term | Summary |
|---|---|---|
| 2-2 | rustc | The Rust compiler |
| 2-2 | Version number | Identifier indicating a specific software release |
| 2-2 | Cargo | Rust tool for dependency management and builds |
| 2-2 | rustup | Manager for Rust toolchains and compilation targets |
| 2-2 | Installation | Setting up software so it can run on your machine |
| 2-2 | Linker | Tool that combines compiled components into an executable |
| 2-2 | stable | Rust's stable release toolchain |
| 2-3 | wasm32-unknown-unknown | Wasm compilation target used for Cloudflare Workers |
| 2-3 | Standard library | Core library providing fundamental types such as `String` (`rust-std`) |

#### Opening and editing files

| First seen | Term | Summary |
|---|---|---|
| 2-4 | Text editor | Software for creating and editing source code and plain-text files |
| 2-4 | File extension | Filename suffix indicating file type (`.rs`, `.html`, etc.) |
| 2-4 | nano | Lightweight text editor that runs inside a terminal |
| 2-4 | cat | Command that prints file contents to the terminal |
| 2-4 | Visual Studio Code (VS Code) | Cross-platform editor supporting folder-level editing |
| 2-4 | Extension | Plugin adding features to an editor |
| 2-4 | rust-analyzer | Editor extension providing Rust completion and jump-to-definition |

#### Getting the version of Hermet used in this book

| First seen | Term | Summary |
|---|---|---|
| 2-5 | CLI | Command-line interface for operating tools via typed commands |
| 2-5 | Git | Version control system for tracking history and restoring past states |
| 2-5 | Repository | Collection of files and change history managed by Git |
| 2-5 | GitHub | Web service for hosting and sharing Git repositories |
| 2-5 | Cloning | Copying a repository and its history to your local machine |
| 2-5 | Commit | Recorded snapshot of changes (identified by a commit ID / hash) |
| 2-5 | HEAD | Git pointer to the currently checked-out commit |
| 2-5 | Cargo.lock | File pinning exact dependency versions used in a build |

#### Creating and checking the bookstore

| First seen | Term | Summary |
|---|---|---|
| 2-6 | Project | Complete set of source code, templates, and config files for a site |
| 2-6 | hermet new | Command that scaffolds a new Hermet project |
| 2-6 | --hermet-path | Option pointing a new project to a local Hermet checkout |
| 2-6 | Relative path | Path written relative to the current working folder (e.g., `./hermet`) |
| 2-6 | Cargo.toml | Manifest describing project metadata and dependencies for Cargo |
| 2-6 | Absolute path | Full path from the filesystem root (`/` or drive letter) |
| 2-6 | hermet check --full | Command validating the project including Rust compilation |
| 2-6 | Warning | Non-fatal notice highlighting a potential issue (`Warnings`) |

#### Running locally and finding where you got stuck

| First seen | Term | Summary |
|---|---|---|
| 2-7 | Local server | Server running on your development machine to handle HTTP requests |
| 2-7 | hermet dev | Command that builds the site and starts the local server |
| 2-7 | Port number | Numeric identifier distinguishing listening programs on one machine (e.g., `8787`) |
| 2-8 | Error message | Output explaining why a command could not proceed |
| 2-8 | --dir | Option specifying the target project folder for a command |
| 2-8 | --port | Option specifying the port number for the local server |

### On to the next chapter

In Chapter 3, you will read the book’s Rust and template files inside `hidamari`, trace where the initial `hidamari` heading comes from, and customize the pages for Hidamari Books.

Next up — Chapter 3 — Hello, Hermet!
