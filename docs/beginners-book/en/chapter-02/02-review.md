## Chapter 2 review — Where will you start tomorrow?

Today you made it all the way to opening the Hidamari Books page. Imagine you shut your laptop, turn in for the night, and open a new terminal the next day. Think of the folder you made at the start, the copy of Hermet you got, and the button you saw yesterday. Which will you need to set up again?

### What stayed and what stopped

Here are just the parts we need from what’s left on your computer in our example. Recognize any names?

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

To check which version of Hermet you picked, go into `hermet`. To open the bookstore page again, start from `hidamari`. The names sit side by side, and the one you choose depends on what you want to do.

When you open a new terminal, yesterday’s files are still there. A server you stopped, though, won’t start up just because the files are there. Keep what you’ve saved separate in your mind from what’s running now, and getting ready on day two takes much less time.

### Three lines for the next day

To go back to work on the page you had open yesterday, start with these three lines in a new terminal.

```sh
cd ~
cd bookshop
cd hidamari
```

Read the end of the line from `pwd` and check for `Cargo.toml` and `src` with `ls`, then open the same store in your editor. We spent quite a while waiting for some installations and builds in this chapter. Tomorrow’s first job is to open files you already have. You won’t need to reinstall Rust or clone Hermet again. What you’ve compiled once is still in `target`, too, so the next `hermet check --full` will finish much faster than on the first day.

### Check your understanding

1. In a new terminal, what do you type to find out where you are and what’s there?
2. You got a number when you checked the Rust version. Does that alone tell you that you have everything you need for Wasm?
3. In which folder, and how, do you check whether your copy matches the commit specified in this book?
4. Your working folder is `bookshop`, at the very top of the figure. You created the store yesterday. Do you need to start again with `hermet new`?
5. You passed the check with `hermet check --full`. What else do you need to open the bookstore page in your browser?
6. On your second attempt to start the server, you see a message saying the port is already in use. Are your files damaged? What should you check before deleting or stopping anything? When is it enough to specify another number with `--port`?

### Answers and explanations

#### 1. Ask separately about the location and the contents

The command `pwd` gives you your current working folder and `ls` tells you the names in it. If you can’t find a file you saw yesterday, check both in order. If you’re simply in a different folder, there’s no need to remake the file.

#### 2. Check the targets you’ve set up

Check the Rust compiler and the environments you’re ready to build for separately. Look for `wasm32-unknown-unknown` in the results of `rustup target list --installed`. It’s fine to see the name for your own computer alongside it.

#### 3. Use the same tools

You’re checking the source code in `hermet`. Run `git rev-parse HEAD` in that folder and compare it with the long number in 2-5. Giving your store the same name doesn’t determine the version of the tools behind it.

#### 4. Go into the store you already have

You don’t need to make a new store. If you’re in `bookshop`, go to the bookstore with `cd hidamari`. Once there, check that you see `Cargo.toml` and `cloudflare.rs`, too.

#### 5. After the check, open up shop

Run `hermet dev` in the bookstore folder and open the URL that appears with `Ready` in your browser. It’s normal for the terminal to keep working without returning to the prompt while the store is open. If you stop the server with the page still up, the heading you’ve already received stays on screen.

#### 6. Is the bookstore already open?

Your files are fine. First, check whether you started the same store in another terminal. If that’s the store you want, you can open it at the URL shown there. In this case, even if you use `--port` to give another number, you’ll get `already running` and the command will stop. You can’t run two copies of the same store at once this way.

Changing `--port` is enough when something other than this store’s `hermet dev` is using `8787`. If you don’t know what’s using it, leave it running and specify another number as we did in 2-8. The last number in the URL you put in your browser changes, too.

### Key terms

#### Finding your way in the terminal

| First seen | Term | A reminder |
|---|---|---|
| 2-1 | Terminal | A window where you type instructions and read the results |
| 2-1 | Command | An instruction you type to have the computer do a job |
| 2-1 | Working folder | The folder that serves as your current starting point |
| 2-1 | Home folder | A place set aside for each person’s files |
| 2-1 | Directory | Another name for a folder |

#### Getting Rust and Wasm ready

| First seen | Term | A reminder |
|---|---|---|
| 2-2 | rustc | The Rust compiler |
| 2-2 | Version number | A number that tells you which release you have |
| 2-2 | Cargo | A Rust tool that gathers the pieces you need and manages the build |
| 2-2 | rustup | A command for managing Rust tools and versions |
| 2-2 | Installation | Getting software ready to use on your computer |
| 2-2 | Linker | A tool that joins several pieces into one program |
| 2-2 | stable | The name of Rust’s stable release |
| 2-3 | wasm32-unknown-unknown | The name of the Wasm target we use in this book |
| 2-3 | Standard library | A collection of basic operations Rust provides |

#### Opening and editing files

| First seen | Term | A reminder |
|---|---|---|
| 2-4 | Text editor | A tool for typing text to make or revise files |
| 2-4 | File extension | The end of a filename that gives a clue to the file type |
| 2-4 | nano | An editor you can use inside a terminal |
| 2-4 | cat | A command you can use to display the text in a file in order |
| 2-4 | Visual Studio Code (VS Code) | An editor that lets you keep several files in view as you work |
| 2-4 | Extension | A small program that adds features to an editor or another tool |
| 2-4 | rust-analyzer | An extension that helps you type Rust and find where names are defined |

#### Getting the version of Hermet used in this book

| First seen | Term | A reminder |
|---|---|---|
| 2-5 | CLI | An interface for using a tool by typing commands |
| 2-5 | Git | A tool that keeps a history of file changes and can retrieve earlier contents |
| 2-5 | Repository | Files managed by Git together with their history |
| 2-5 | GitHub | A service for putting Git repositories online and working together |
| 2-5 | Cloning | Copying a repository to your computer so you can follow its history |
| 2-5 | Commit | A record of a set of changes. Its number is also called a commit ID or hash. |
| 2-5 | HEAD | A marker pointing to the commit currently selected in Git |
| 2-5 | Cargo.lock | A file recording the versions of other programs used in a build |

#### Creating and checking the bookstore

| First seen | Term | A reminder |
|---|---|---|
| 2-6 | Project | The set of files for making a site |
| 2-6 | hermet new | The command to make a new project |
| 2-6 | --hermet-path | Specifies where to find Hermet |
| 2-6 | Relative path | A location given from a starting point such as your working folder |
| 2-6 | Cargo.toml | A file telling Cargo the name of the project and what it needs for a build |
| 2-6 | Absolute path | A location written from the outside (`/` or a drive name) that points to the same place wherever you are |
| 2-6 | hermet check --full | A line that checks the site, including Rust compilation |
| 2-6 | Warning | Something needs attention even though you can keep working |

#### Running locally and finding where you got stuck

| First seen | Term | A reminder |
|---|---|---|
| 2-7 | Local server | A server that receives and answers requests on your computer |
| 2-7 | hermet dev | The command to build a site and start a local server |
| 2-7 | Port number | The number of the reception desk at the destination |
| 2-8 | Error message | A message explaining why a job couldn’t go ahead |
| 2-8 | --dir | Specifies the folder to check |
| 2-8 | --port | Specifies which port number to use |

### On to the next chapter

In Chapter 1, we traced where a book title came from. One title has already arrived at our local bookstore. It’s that big `hidamari` you saw at the very top of the browser. You only typed those eight letters once. Which file are they in?

We’ll start the next chapter by finding that spot before we change anything. Once we’ve found it, you’ll finally put up a new sign with your own hands. Keep the bookstore folder open as you go on.

Next up — Chapter 3 — Hello, Hermet!
