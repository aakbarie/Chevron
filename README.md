# Chevron

A code editor written in Rust, designed for working with AI agents. Files are on the left, the page is in the middle, and agents are on the right. In the [split screen](#split-screen), code, a terminal and agents each have a place of their own. [Several projects](#several-projects-at-once) can be open at once, each with its own files, programs and agents.

![A change that an agent proposes, with its reason, the tests that pass with it, and buttons to accept or reject it](docs/images/review.png)

The [user guide](docs/user-guide.md) explains every page, step by step and with pictures, for people who don't write software for a living. Agents in Chevron can look things up in it. This page has the details.

Type does most of the work: Garamond for titles and prose, Inter for the interface, Geist Mono for code. Keywords are set in a heavier weight instead of a colour, and [Markdown](#markdown) is set like a page. Light and dark follow the system.

Four details come from television. A ring dials when you open a folder, a [cloud](#the-cloud) drifts in that ring while an agent talks, a red light glides along the top edge while something is working, and an amber dot means that something is waiting for you.

Colours are soft, and only as strong as what they say matters: mistakes are stronger than hints, and code stays quiet. The rules, with the studies behind them, are at the top of `src/theme.rs`, and the tests hold the colours to them.

## Run it

```
cargo run --release
cargo run --release -- path/to/folder
```

**Windows:** `scripts\windows.ps1` runs the tests and builds `target\windows\Chevron.exe`. With `install`, it also copies Chevron into the folder `Chevron` in your home folder and adds it to the Start menu. Windows runs no scripts unless it is told to:

```
powershell -ExecutionPolicy Bypass -File scripts\windows.ps1 install
```

- It needs Rust, and nothing that asks for administrator rights. If you have Microsoft's C++ tools, Rust's usual setup works as it is.
- Without those tools, use Rust's GNU toolchain (`rustup default stable-x86_64-pc-windows-gnu`). It needs `dlltool.exe` on the PATH: run `rustup component add llvm-tools`, then copy `llvm-ar.exe` from the toolchain to `%USERPROFILE%\.cargo\bin\dlltool.exe`.
- **Without Rust:** GitHub builds the program for every pull request and every change of `main`. Sign in to GitHub, open the newest run of **Windows** under **Actions**, and download `chevron-windows`. Put `Chevron.exe` in a folder of its own, because it keeps your projects beside itself.
- `Chevron.exe` works by itself and needs no other package. No company has signed it, so Windows may warn about it the first time.

**How far this is tested on Windows:** Chevron was made there first, and its first versions were used there. What came later was written on a Mac, such as requests, several projects at once and the split screen. Their tests pass on Windows on GitHub, but nobody has used them there yet.

**Mac:** `scripts/mac.sh` runs the tests and builds `target/mac/Chevron.app`. `scripts/mac.sh install` also copies it to the `Applications` folder in your home folder. It needs Rust and Apple's command line tools (`xcode-select --install`).

- The app is for the kind of Mac that built it, Apple silicon or Intel, with macOS 11 or later.
- It is not signed by an Apple developer account, so another Mac warns about it or doesn't open it. Build it there instead.
- An app that doesn't start from a terminal doesn't know where your programs are. So Chevron asks your shell for its `PATH` when it starts, and waits up to four seconds for the answer.
- Chevron can't be chosen under **Open With** in the Finder yet.

**How far this is tested on a Mac:** all tests pass on macOS 27 with Apple silicon. The app has run an R script with a plot there. It has not been tried on an Intel Mac or an older macOS. The coding agents, the installation of code help and servers over SSH have not been tried on a Mac either.

**Linux:** `scripts/linux.sh install` builds and installs it for the current user, and `scripts/linux.sh test` runs its tests. The script lists the packages it needs.

## Shortcuts

On a Mac, press Cmd for Ctrl and Option for Alt. macOS needs some of these keys itself, so a few are different there:

| Keys on a Mac | Action |
|---|---|
| Option+Cmd+F | Replace in the file |
| Ctrl+Space | Offer names |
| Ctrl+Minus | Go back to where you were |
| Ctrl+Tab, Ctrl+Shift+Tab | Go to the next or the previous tab |
| Ctrl+`, Ctrl+Shift+` | Show or hide results, go to the terminal |

On most Mac keyboards, F1 to F12 need the Fn key as well. If you type in several languages, macOS may use Ctrl+Space to change between them. You can turn that off in the settings of your keyboard.

The keys on Windows and Linux:

| Keys | Action |
|---|---|
| Ctrl+Shift+P | Show all commands, with their shortcuts |
| Ctrl+P | Go to a file |
| Ctrl+G | Go to a line |
| Ctrl+F, F3 | Find, find next |
| Ctrl+H | Replace in the file |
| Ctrl+Shift+F, Ctrl+Shift+H | Search in the project or in all projects, replace in the project |
| Ctrl+\, Ctrl+Shift+\ | Show one or two pages, go to the other page |
| Ctrl+Shift+E | Read a Markdown file as a finished page, or write in its text. [More](#markdown) |
| Ctrl+Space, F1 | Offer names, explain the name at the cursor |
| F12, Shift+F12, Alt+Left | Go to the definition, find all uses, go back |
| F2 | Rename everywhere |
| F8, Ctrl+Shift+M | Go to the next problem, show or hide all problems |
| Ctrl+Shift+T | Tidy up the file |
| Ctrl+S | Save |
| Ctrl+/ | Comment or uncomment |
| Ctrl+Enter | Run the selection, or the statement at the cursor |
| Ctrl+Shift+Enter | Run the whole file. In Rust, build and run the program |
| Ctrl+Alt+Enter | Run the chunk at the cursor and go to the next |
| Ctrl+. | Stop the running code |
| F5, F9 | Debug the file, set or remove a breakpoint. [More](#finding-mistakes-step-by-step) |
| Ctrl+B, Ctrl+J, Ctrl+` | Show or hide files, agents, or results |
| Ctrl+Shift+` | Go to the terminal |
| Ctrl+Shift+J | Turn the split screen on or off |
| F6, Shift+F6 | Go to the next or the previous pane: page, terminal or results, agents |
| Ctrl+L | Ask an agent |
| Ctrl+R | Review the changes or the plan an agent proposes |
| Ctrl+Shift+K | Show or hide all projects |
| Ctrl+Shift+R | Show or hide requests |
| Ctrl+K, Ctrl+T | Show or hide the board, add a task |
| Ctrl+Shift+A | Show or hide the page of a project in Rust |
| Ctrl+Shift+U | Show or hide the user guide |
| Ctrl+Shift+G | Show or hide Git |
| Ctrl+E | Show or hide the explorer |
| Ctrl+Shift+B | Show or hide Memory Alpha |
| Ctrl+Shift+D | Deploy to Posit Connect |
| Ctrl+Shift+I | Show or hide integrations |
| Ctrl+1 to Ctrl+9 | Go to an open project, by the place of its tab |
| Ctrl+Shift+Page Up, Ctrl+Shift+Page Down | Go to the previous or the next open project |
| Ctrl+Shift+W | Close the project |
| Ctrl+Shift+N | New note |
| Alt+Enter, Ctrl+click | Open the link or tag at the cursor. In code, Ctrl+click goes to the definition. |

## Several projects at once

Open a second project, and both get a tab at the top of the window. Each one keeps its files, unsaved work, R and Python sessions, terminals, board, Git page and agents. All of it goes on while you look at another project.

![Four open projects as tabs with coloured dots, and the agents of all of them on the right](docs/images/projects.png)

| Dot on a tab | What it means |
|---|---|
| Amber | It needs you: a change or a plan to review, a question, code that is paused, or a terminal that rang its bell |
| Red | An agent, code or a program in a terminal is working |
| Grey | Work that took more than five seconds was finished while you were elsewhere |

Point at a tab to read who is working there, what is waiting and what isn't saved.

- **To open one more**, use the + at the end of the tabs, the project's name above the files, or **Open Folder…**. A project that is open already comes to the front instead.
- **Agents** are listed for all projects. Those of the project in front come first, and the others show their project's name. Click one to go there. Ctrl+R also takes you to the project of the next change that waits.
- **A change is always saved in its own project**, also when you accept it from another one, and also when the file has unsaved work there.
- **Each file is open once.** If you open one that belongs to another open project, Chevron goes to that project.
- **Coding agents in a terminal** count as working while they print something. Their tab turns amber when they ring the terminal's bell. Some only do that if their own settings say so.
- **Closing a project** ends its sessions and terminals. Chevron asks first if something is unsaved or still running. Agents in the window finish their task, and what they propose still arrives. The only project leaves its files and terminals in the window.
- **The next start** brings all tabs back. The project in front opens at once, and the others when you go to them. Projects on a drive that isn't connected come back together with it. Folders on a server don't come back by themselves. If two windows were open, the tabs are those of the one that changed last.
- **To save memory**, the language servers of a project end after it has been in the background for ten minutes. They start again when you return. R and Python sessions and terminals stay.

All tabs share one window, so two projects can't be beside each other on two screens. For that, start Chevron a second time. On a Mac, `open -n -a Chevron` in a terminal does that.

**How far this is tested:** with pretend agents and sessions, up to twelve projects, and one real shell that rings its bell. It has not been used for a whole day of work yet, and nobody has measured how much memory many busy projects need.

## Split screen

Ctrl+Shift+J, or the button with three panes at the top right of the page, gives code, a terminal and agents a place each. They stay there until you turn it off, also after the next start.

![Code above a terminal on the left, and on the right two conversations with agents as tabs, with a cloud in a ring](docs/images/split.png)

| Pane | Its tabs |
|---|---|
| Code | Your files and tables, and pages such as the board or Git |
| Terminal | Each terminal, and the results of R and Python |
| Agents | Each conversation about this project, the newest last |

- **Each project has its own.** The first time that you see a project in the split screen, Chevron starts a terminal in its folder. On a server it waits until you select **Terminal**, as it may need your password.
- **The terminal stays** when you open the board or another page above it. Without the split screen, such a page has the whole height.
- **A dot on a conversation** has the same colours as one on a project. You can close the tab of a conversation that is over. It isn't deleted: the arrow beside the tabs, **Other Conversations**, brings it back. That list also has those of other projects.
- **To make a pane larger**, drag the edge between two. Ctrl+J and Ctrl+` hide the agents and the terminal, and show them again. The sizes are not kept for the next start.
- **F6** goes from pane to pane, also out of a terminal. While you write to an agent, Ctrl+Tab goes to the next conversation.
- **In a window that is narrower than 980 points**, there is no room for files and agents at the same time, so one of them is hidden.

**How far this is tested:** with pretend terminals and agents, and once with the real zsh in two projects on a Mac. The cloud has followed made-up answers so far, and not yet those of a real agent.

## Editing

- **Search and replace** work in one file or in the whole project, with whole words, exact case or a regular expression. Before replacing in the project, you see every place and can leave files out. Undo brings all files back, as long as nobody has changed them since.
- **All Projects** at the top of the search page looks through every project on this computer and in your team's folder. The open project comes first, and projects on a network drive come last. Nothing can be replaced there, so that one click never changes several projects.
- **Searching again is faster.** Chevron remembers which groups of three letters occur in each file, and doesn't open a file that cannot have what you are looking for. It always reads a file again if its size or date has changed. This stays in memory and ends with the program, because on disk it could tell others which words a file has. Agents that search a project get the same help.
- **Two pages** can be beside each other: two files, or two places in the same one.
- **A project opens the way you left it.** To turn that off, use "Reopen Files with Their Project: On or Off" in the list of commands.
- **Work that you haven't saved survives a crash.** Chevron keeps a copy of it in its own folder (`%APPDATA%\Chevron\Unsaved` on Windows, `~/.config/chevron/Unsaved` on a Mac and on Linux) until you save the file or close it without saving. The next start brings it back.
- **Screen readers** get the names of all buttons, lists and fields.

## Markdown

A file that ends in `.md` opens as a finished page. **Read** and **Write** above it, or Ctrl+Shift+E, change between the page and its text. The user guide, the answers of agents and the preview in the Explorer look the same.

- **Everything GitHub shows** is there: tables, lists of things to do, footnotes, notes such as `> [!NOTE]`, code in its colours, and the few HTML tags that READMEs use. Links between notes (`[[Name]]`) and formulas work too.
- **Side by side.** Ctrl+\ shows the text on the left and the page on the right, which follows the cursor.
- **It is more than a picture of the text.** Links lead to files, headings and lines. A click ticks off a point, and is saved and taken back like any other change. Words can be selected and searched, and the keyboard reaches every link.
- **It opens where you were.** After reading, **Write** starts at the place that was on the screen.
- **Notebooks and reports** open as text with their chunks, and **Read** shows them without the signs.
- To open Markdown as text every time, use “Open Markdown as a Finished Page: On or Off” in the list of commands.

**Nothing is loaded from the network to show a page.** A picture from the web is a link. A page in a project shows only pictures from that project, and links can't reach other computers or start programs.

**What is missing:** drawings (`.svg`), diagrams that are written as code, and large formulas, such as a matrix. They stay as they were written. Other HTML loses its tags and keeps its words. Results of chunks are not shown.

## Code help

For R, Python and Rust files, Chevron offers names while you type, marks mistakes, explains functions, and shows the parameters of a call. It also goes to definitions, finds every use, renames, and tidies up.

- The answers come from the language servers that other editors use too: `python-lsp-server` with `pyflakes` and `black`, `languageserver` with `lintr` and `styler`, and `rust-analyzer`. They run on your computer, and your code stays there.
- If they are among your packages already, Chevron uses those. Otherwise, choose **Set Up Code Help…** below the page. You see the exact command first. The packages go to a folder of Chevron's own (`Helpers`), so yours stay as they are.
- A server runs in the R or Python that you agreed to for the folder. Without that, Chevron starts nothing.
- Waves mark errors and warnings. Dots mark matters of style, which don't count as problems.
- Renaming changes open files on the page, and saves the others. "Undo Last Change in Closed Files" in the list of commands takes that back. Names that belong to a package can't be renamed.
- Without a server, Ctrl+Space offers the words of the file.
- To turn it off, use "Code Help: On or Off".

R's server renames only within the file. Files over 1 MB get no code help.

**Rust is different in three ways:**

- **It asks first.** To get to know a project, rust-analyzer builds it, and that runs the build scripts and macros of the project and its libraries. Chevron starts it only for projects where you have chosen **Start**. From then on, a changed build script such as `build.rs` or a changed macro runs without another question, also one from an agent that you have accepted: at once if the file is open, and otherwise the next time you save a Rust file. That happens outside of the [sandbox for tests](#checks-before-you-review). The page with the changes says so before you accept one. What it builds goes to `target/rust-analyzer`, so it never gets in the way of Cargo.
- **The compiler looks when you save.** Mistakes in how the code is written show while you type. Wrong types and most others show after you save.
- **It reads first.** The line below the page says "Reading the project…". That took 6 to 9 seconds for a small project, and takes longer for one with many libraries.

If a project can't be read, for example because of a mistake in `Cargo.toml`, the same line says so. Code help doesn't add `use` lines for you, and a file without a `Cargo.toml` gets little help. If you close Chevron while the compiler looks, that one look still goes to its end.

**How far this is tested:** the window is tested with a pretend server. Three more tests go the whole way with the real ones, up to renaming, and passed with R 4.6.2, Python 3.14.11 and Rust 1.100.1 on Windows. The installation of rust-analyzer through Chevron has not been tried. They only run when asked for: `cargo test real_ -- --ignored`.

## R and Python

Chevron runs R and Python code with the versions installed on your computer. It needs no extension, Jupyter or extra package.

- Each language has one session, so variables stay from one run to the next. The session ends when you close the folder.
- What the code prints and draws appears under the page. Click a plot to enlarge it. At the prompt, the up arrow brings back earlier code.
- Code runs as it is on the page, saved or not.
- Before Chevron starts a program in a folder for the first time, it shows the full path and asks. A `.venv` in the folder is offered first.
- To change the program later, choose "Choose R or Python Version…" from the list of commands.
- Keys and passwords come from [Integrations](#integrations), so they don't have to be in your code.

Stopping Python keeps your variables. Stopping R ends its session, so its variables are lost. Code cannot ask for input yet: `input()` in Python reports an error.

**How far this is tested:** the window is tested with a recorded R session and a pretend one. Two tests start the real programs, and passed with R 4.6.2 and Python 3.14.11 on Windows, and with R 4.6.1 and Python 3.12.9 on a Mac. They only run when asked for: `cargo test -- --ignored with_the_installed`. `tables_of_the_installed` does the same for tables, and passed with data frames of R, pandas and polars on Windows. On a Mac, only the one for R has been run.

## Variables and tables

The list beside the results shows what your session holds: tables first, then values and functions. **Variables** hides it.

- Click a table to look at it. Click the name of a column to sort by it, type to see only the rows that contain a word, and rest the pointer on a name for a summary of the column.
- A `.csv` or `.tsv` file opens the same way, up to 1 GB. **Open as Text** shows it as a page.
- Only the rows on show are read, so size hardly matters: two million rows sort in less than a tenth of a second.
- After `visits$` in R, or `visits["` in R and Python, Chevron offers the names of the columns.

Tables can't be changed here, only looked at. Agents never see variables or tables.

## Maps

![An invented island with districts in five shades of blue and clinics as dots](docs/images/map.png)

Files that end with `.geojson`, `.gpkg` or `.shp` open as a map. So does a table in R that knows where its rows are, with **Map** at its top: an `sf` table, or one with number columns called `lon` and `lat`. Chevron reads them with the R package `sf`, which has to be installed. Python has no maps here yet.

- **Add Layer…** puts another file of the project or another table of R on the same map. Each layer has a switch, and can have areas, lines and points at once.
- **Shade by a column…** gives numbers five classes with about the same number of places in each. Words get up to three colours, and all others share a gray one.
- A click on a place shows its row, and **Show in Table** leads there. Everything works with the keyboard: arrows, plus, minus, 0 for everything, and Enter for the place in the middle.
- The first layer decides how the Earth is laid flat. Areas keep their true proportions, unless nothing says where on Earth they are.
- Of more than 100,000 shapes, some are left out evenly, and the page says so.

**Chevron looks for the mistakes that R doesn't mention**, and shows code that helps:

| In one layer | In two layers |
|---|---|
| No coordinate system, or one that doesn't fit the numbers | No place in common |
| Latitude and longitude swapped | Points that lie in none of the areas |
| Areas that come out too large or too small, as in the projection of web maps | Different coordinate systems |
| Places outside of the area that a coordinate system is made for, or at 0, 0 | |
| Borders that cross themselves | |
| The same shape in several rows, as after a join | |
| Names of columns that a shapefile has cut | |

Nothing about a map leaves the computer. R writes the shapes into a temporary file, which Chevron deletes as soon as it has read it. There are no streets behind the map, because a server would then know where you are looking. Agents get the coordinate systems, the names of the columns and what Chevron found, but no coordinates, values or distances.

**What it can't do:** draw or change borders, look up addresses, show satellite pictures, or make a map for print.

**How far this is tested:** the window is tested with recorded answers of R, made from an invented island with `assets/run/samples/maps.R`. `cargo test -- --ignored maps_with_the_installed_r` makes these mistakes on purpose in the real R, and passed on a Mac with sf 1.1-3. Maps have not been tried on Windows, or in a folder on a server, where files with more than 5 MB of shapes can't be read.

## Finding mistakes step by step

Click beside a line number, or press F9, to set a breakpoint. **F5** runs the file and pauses there. While it is paused, you see the variables of that function, and the prompt runs code as if it stood in it.

| Key | What it does |
|---|---|
| F5 | Run the file and pause at breakpoints, or go on to the next one |
| F10 | Go one line further. Without a breakpoint, this starts the file at its first line |
| F11, Shift+F11 | Go into the function that this line calls, or out of this one |
| F9, Shift+F9 | Set or remove a breakpoint, or say when it counts |
| Ctrl+. | Stop. Your variables stay |

- A breakpoint can have a condition, such as `i == 500`. Then the code pauses only when that is true. Right-click the breakpoint to set it.
- An error that nothing in the code handles pauses as well, right where it happened. The variables are still there to look at.
- The path above the results shows which function called which. Click one to see its variables.
- Breakpoints also work in files that yours brings in: with `source()` in R, and with `import` in Python as long as they are in the open folder. They stay with their lines while you type, and come back with the project.
- In R, arguments that the function has not used yet are listed as "not used yet", because looking at one would evaluate it.
- `breakpoint()` in Python code pauses even when you run the file normally. In R, `browser()` does so while you debug.
- It works on servers in the same way. Reports, packages that are loaded with `library()`, and Python code in other threads run without pausing.

Debugging makes code slower: in R by about a millionth of a second for every statement, in Python only in functions with breakpoints.

**How far this is tested:** `cargo test -- --ignored debugging_with_the_installed` goes through the same steps with the real programs, and passed with R 4.6.2 and Python 3.14.11 on Windows, and with R 4.6.1 and Python 3.12.9 on a Mac.

## Reports and notebooks

Quarto (`.qmd`), R Markdown (`.Rmd`) and Jupyter (`.ipynb`) files open as pages, with the code in chunks of its own.

- Press the arrow beside a chunk to run it. Ctrl+Alt+Enter runs the chunk at the cursor and goes to the next one.
- Ctrl+Shift+Enter runs all chunks except those with `eval=FALSE` or `#| eval: false`.
- In a script, a line that starts with `# %%` begins a chunk.
- A notebook is saved in its own format. Cells you didn't change stay exactly as they were, with their results. A cell you did change loses its old results.

**What is missing:** results appear below the page and not under each chunk, and results saved in a notebook are kept but not shown. Reports are not rendered. Code help doesn't work inside of chunks yet. Jupyter's own commands, which start with `%` or `!`, are left out.

## Terminal

Ctrl+Shift+` opens a terminal in the project's folder. **New Terminal** offers the shells on your computer: PowerShell, the Command Prompt and Git Bash on Windows, or your own shell on a Mac and on Linux.

- Programs that use the whole screen work, such as `vim`, `less` or a coding agent. They get every key except those with Ctrl+Shift and Ctrl+`, which stay with Chevron. While several projects are open, that is also true for Ctrl+1 to Ctrl+9, and in the split screen for F6.
- Ctrl+C copies what is selected. If nothing is, it stops the program. Ctrl+V pastes. If you paste several lines into a shell that would run them at once, Chevron shows them first.
- Hold Ctrl and click a file name to open it, at its line if there is one.
- On a Mac, Cmd+C copies and Cmd+V pastes, and Ctrl+C always stops the program. Every shortcut with Cmd stays with Chevron. Option types letters such as @ and [, as it does elsewhere.
- If a program is still running, Chevron asks before it closes the terminal.

A terminal does not get your keys from [Integrations](#integrations), because an agent that you start there could read them. Programs in it can't read or change the clipboard by themselves.

**How far this is tested:** the window is tested with pretend terminals. One test starts the real shell, and passed with Windows PowerShell and with zsh on a Mac: `cargo test with_the_installed_shell -- --ignored`.

## Servers

**Open Folder on a Server…** works with folders on a Linux server, over SSH. Enter the server and the folder. Names from your `~/.ssh/config` are offered.

- Chevron uses the SSH program of your computer, so your keys, your settings and the servers you know already apply. If a server asks for a password or is new to you, Chevron asks you in the window. A password is never saved. If you like, Chevron remembers it until no folder on a server is open any more. For a server that stays connected, or that you went to in the explorer, it can remember it until you close Chevron.
- Files, search and saving work like they do here. If somebody else changed a file in the meantime, Chevron tells you before it saves.
- R and Python run on the server, next to the data, and you see results, plots, variables and tables here. Chevron asks before it starts a program there. Your keys from Integrations stay on this computer.
- A new terminal is one on the server.
- The board, planning by agents and [agents in the window](#in-the-window) work there. An agent has its program on this computer and reaches the project only through Chevron, so it proposes and you decide, as always. **Let Agents Use This Project: On or Off** keeps them out of one project.
- Git is the one that is installed on the server, version 2.31 or newer. See [below](#github) for pulling and pushing.

Nothing is installed on the server. To run code, Chevron puts three small scripts for Python, or four for R, into `~/.cache/chevron/run` there.

**Everything on the server.** The list of files shows the project. The [explorer](#explorer) shows the rest: each server that you know has its place there, with **Home**, **All Folders** and its drives, also those on the network. **Browse…** in the window for a new folder leads to the same list, and so do **Open File…**, **Open Folder…** and **Save As…**.

- Your account on the server decides what you see. A drive on the network has to be mounted on the server.
- Chevron connects when you select a server, and not before. The connection stays until you close Chevron.
- A folder that doesn't answer is given up after about 15 seconds, so a drive that is gone holds nothing up. Searching the names below a folder ends after 20 seconds, and the bottom row says that there may be more.
- Files can be opened, saved, renamed, uploaded and downloaded there, and folders can be made. Chevron doesn't move, copy or delete files on a server, because there is no bin to bring them back from.
- Agents see nothing of it. They stay in the project.

**Upload and download.** Right-click a folder in the list of files for **Upload Files…**, and a file or folder for **Download…**. You can also drop files into the window, or use **Upload to …** in the explorer. For folders outside of the project, use the explorer on the server. Before an upload, Chevron shows what would go where, and which files may hold data.

- Each file goes into a temporary one first, so nobody finds half of it. An upload asks before it replaces something, and a download never replaces anything.
- The files have a connection of their own, so you can go on with your work.
- Files with passwords or keys stay where they are, in both directions. So do links to folders, and folders such as `.git`, `.venv` and `node_modules`.
- One folder can have up to 20,000 files. For more, pack them into one file first.

**Stay connected.** **Connect Servers…** in the menu with the three dots has a switch for each server. While it is on:

- Chevron connects when it starts, and the projects that were open on the server come back in their places.
- All folders on that server share one connection, so you enter a password once and not for every folder.
- After a break, Chevron connects again by itself: first after a few seconds, then less and less often, up to every five minutes. **Try Now** doesn't wait.
- If the server refuses your password or key, or its own key is not the one you know, Chevron stops and says **Needs you**. It doesn't try again by itself, because some servers lock an account after a few wrong tries.

With an SSH key, nobody has to type anything when Chevron starts. With a password, Chevron asks once each time.

**What only works for folders on this computer:** the page with the guide, Memory Alpha, the page for apps in Rust, code help, tests of proposed changes, agents that are started elsewhere, Deploy, and sharing with the team. A new project can't start on a server either: make the folder there, and open it. A file with a table opens as text, up to 5 MB. To look at a larger one, read it with R or Python on the server, or download it.

**How far this is tested:** a shell on the same computer plays the server, also for breaks and for servers that stay connected. The real R and Python passed that way too, and the real OpenSSH programs ask for a password through Chevron. An earlier version has opened a folder on a real server. The explorer, agents, the board, Git, uploads and downloads have not been tried with one yet.

## Agents

Agents can work in the window, you can start them elsewhere on this computer, or they run on a server. Either way you decide about every change.

### In the window

Three agents can work here. GitHub Copilot and Claude Code have to be installed, and they use your own account, or [models from Microsoft Foundry](#models-from-microsoft-foundry). [Chevron Agent](#chevron-agent) is a part of Chevron, and works with a model that you connect.

1. Choose **Connect Agents…** and switch one on under **In this window**. The sheet shows the program that Chevron will start. **Ask an Agent…** (Ctrl+L) opens the same sheet if none is switched on yet.
2. Write what you want in the agents' column and press Enter. The agent also learns which file is open and which lines you selected. The column shows what it is told, what it does and what it says.
3. Press Ctrl+R to review what it proposes.

Chevron talks with Copilot over the Agent Client Protocol (`copilot --acp`), and with Claude Code in its own format. Each task has a program of its own, started in an empty folder. It gets the tools below and no others: commands, files, web pages and other MCP servers are switched off.

Claude Code uses the account and the model from your own settings, but Chevron switches off your hooks and those of your plugins. Hooks are programs that Claude Code starts by itself, and they would see what is said here. Two kinds still run: hooks that your organisation has set for Claude Code, and your personal hooks for Copilot, which has no switch for them.

#### The cloud

The ring above the box where you write shows how the agent in this conversation is doing. Its words appear right above it.

| What you see | What it means |
|---|---|
| A grey cloud that stands still | It has nothing to do |
| A blue cloud that turns slowly | It is thinking, reading or changing something |
| Lights that flicker in the cloud | It is writing. Only words that really arrive make it flicker |
| The mark on the ring is amber | It waits for you: a question, or a change to review |

The lights are soft, and the brightness of the whole cloud stays nearly the same, because quick flashes hurt some people. **Turn Animations On or Off** in the list of commands stops all movement. The words beside the ring say the same either way. Agents outside the window have no cloud, as Chevron doesn't hear them talk. The cloud has no voice: nothing is read aloud.

#### Chevron Agent

Chevron's own agent runs inside the window, with your model. **Connect a Model…** connects one, and asks it one short question to see whether it works.

| Place | You enter | How Chevron asks |
|---|---|---|
| Microsoft Foundry | The resource, a key, the name of a deployment with a Claude model | `https://<resource>.services.ai.azure.com/anthropic/v1/messages` |
| Amazon Bedrock | The region, an API key for Bedrock, the name of a Claude model, such as `anthropic.claude-opus-5-5` | `https://bedrock-mantle.<region>.api.aws/anthropic/v1/messages` |
| Ollama 0.14 or newer | The name of a model that can use tools. The address only if it isn't on this computer, and then with `https://` | `<address>/v1/messages` |

All three speak Anthropic's Messages API, so other models in Foundry and Bedrock don't work here. In Bedrock, not every Claude model is available this way.

- **What it can do.** It has the [tools below](#what-agents-can-do) and one more, for the list of its steps. There is no tool to run a command, to save a file or to open a web page.
- **Plan First**, below the box where you write, keeps it from proposing changes until you have read its plan.
- **Several models.** Click the name of the model to use another one, also in the middle of a conversation. The new one gets what was said so far.
- **Long conversations.** From 160,000 tokens on, the model writes a summary, and goes on with that. With Ollama, this happens at three quarters of what it lets the model read. Set its context length to 32,000 or more (`OLLAMA_CONTEXT_LENGTH`), or it forgets the beginning without saying so.
- **Costs.** A grey line says how many tokens each question took, but not what they cost. Chevron marks what the service can keep for the next step, which makes long work much cheaper. One question can take up to 60 steps.
- **If the service is busy**, Chevron asks up to five times, with longer pauses each time. It doesn't switch to another model by itself.
- **The key** is where the other keys are, see [Integrations](#integrations). It goes only to the service, never to another agent, and never on a command line.
- **Models in Ollama whose names end with “cloud”** run on Ollama's servers. What the agent reads goes there. The conversation then says “in the cloud of Ollama”.

**How far this is tested:** a pretend server on the same computer plays the model, from the first question to an accepted change, also with wrong keys, busy servers, broken connections and conversations that get too long. With a real model of 9 billion parameters in Ollama 0.40 on a Mac, it read a small file, proposed the right change, answered a question about it, and stopped when it was told to: `cargo test a_real_model -- --ignored`, with the name of a model in `CHEVRON_TEST_MODEL`. It has not been tried with a real resource in Microsoft Foundry or a real account of Amazon Bedrock.

#### Models from Microsoft Foundry

**Connect Microsoft Foundry…** gives Claude Code and GitHub Copilot models from your organisation's own resource instead of those of your account. The programs stay the same, and so does everything around them: Chevron's tools, the data rules and your decision about each change.

| You enter | What Chevron does with it |
|---|---|
| Resource | A name, or an address that ends with `services.ai.azure.com`, `openai.azure.com` or `cognitiveservices.azure.com` |
| Key | Keeps it where the other keys are, see [Integrations](#integrations) |
| Deployments for Claude Code | Uses one as its model, and the smaller one for quick steps |
| Deployment for GitHub Copilot, and which model it is | Asks models from OpenAI over the Responses API from GPT-5 on, others over chat completions, and Claude models the way Anthropic does |

- An agent without a deployment goes on with your own account.
- Chevron tells the agent through the environment of its process, and never on its command line, where others could read the key. It writes nothing into the settings of Claude Code or Copilot. What those say about another provider doesn't count here.
- Without a key, Claude Code signs in with Microsoft Entra ID, for example as the account of the Azure CLI (`az login`). It needs the role Foundry User for the resource. Copilot needs a key.
- Before it connects, Chevron asks the resource for its list of models, with your key. That costs nothing. Whether a deployment exists shows with the first question.
- **What Left This Computer…** names the agent, not the resource. The conversation says which deployment the agent uses.
- Codex and other agents that you start elsewhere have settings of their own for this.

**How far this is tested:** the real Claude Code and the real Copilot CLI ask a pretend resource on the same computer. They go there with the right key and deployment, and say what is wrong if it refuses them: `cargo test foundry -- --ignored`. It has not been tried with a real resource, and signing in without a key has not been tried at all.

**With a Copilot licence from your organisation**, two of its policies have to be on: “Copilot CLI” and “MCP servers in Copilot”. If an agent works without Chevron's tools, Chevron tells you.

### Started elsewhere

Chevron is a server for the Model Context Protocol (MCP), so agents in a terminal or in another editor can work with it.

1. Choose **Connect Agents…**, and press **Connect** beside Claude Code, Codex, GitHub Copilot or Copilot in VS Code. The sheet shows the command that this runs. Chevron changes nothing before you press the button.
2. Start the agent in the folder of a project, and tell it to use Chevron.
3. What it proposes appears in the agents' column, with its reasons. Press Ctrl+R to review it. If Chevron is closed, proposals wait until you open it.

**Connect** does not bring an agent into the window: you talk to it where you started it. The agents' column then calls it “Connected elsewhere”.

### On a server

An agent that runs on a server all the time can take a task from the board, if it speaks A2A, the common protocol between agents.

1. Open **Integrations** and choose **Agent on a Server**. Type its address. Chevron reads its public card, which says who runs it and what it can do.
2. Paste the access token that its owners gave you, if it needs one. The token goes where the other keys go, and only to the address on that card.
3. Open a task in the **To Do** column and choose **Give It to …**. Pick the files that go with it. **Show What It Gets** shows the complete text.
4. The agent's questions and answers appear in the agents' column. What it changes arrives as a proposal, and you review it like any other.

- **It gets only what you send**: the task, its specification, earlier decisions about it and the files you picked. Passwords, keys and labelled personal numbers are taken out first, data files can't be picked, and each transfer is listed under **What Left This Computer**. Chevron can't control what happens to the text on the server.
- It has none of Chevron's tools. It sees no other file, and it can't write to the board.
- Connections need https, except to an agent on this computer. Chevron follows no redirects, and it doesn't open links in the answers.
- You can close Chevron while the agent works. The next window asks how it went.
- A2A 1.0 (JSON-RPC and HTTP) and 0.3 (JSON-RPC) work. Agents that ask for a sign-in in the browser, a client certificate or gRPC don't. Chevron asks for news every few seconds, and doesn't check signatures on cards.

This has been tried with a pretend agent only, not with one on a real server.

### What agents can do

| Tools | What the agent can do |
|---|---|
| `list_files`, `read_file`, `search_files` | Look at the project's code, without passwords, keys and private numbers. Data files never open. |
| `search_memory`, `read_memory` | Ask Memory Alpha about your other projects and notes, except those you switched off |
| `read_board`, `propose_plan` | See the project's board, and propose milestones, epics and tasks |
| `take_task`, `update_task` | Work on a task from the board, and say how it is going |
| `propose_edit`, `propose_file`, `propose_note` | Propose a change or a note |
| `check_maps` | See the coordinate systems and columns of your open maps, and what Chevron found wrong. No coordinates and no values. |
| `check_guide` | See what the README and the user guide still need, and how to write them |
| `how_to_use_chevron` | Look up in Chevron's own user guide how something is done, so that you can ask an agent about Chevron itself |
| `check_proposals` | See what you decided, and wait for it |

These tools don't write to your files, with one exception: an agent keeps its own task on the board up to date. `App::decide` in `src/agent.rs` is the only way a proposed change can be saved, and only you can start it:

- A change is refused if the file is different from what the agent saw.
- A change to anything outside the project is refused.
- An agent can edit a file whose passwords it was not shown. They stay in place, and it can't move or change those lines.

### Checks before you review

A proposal says at the top whether it works, in one sentence: "All 42 tests pass with this change."

- **Mistakes in the code** are found by themselves. R, Python or Rust only reads the proposed files for that, and runs nothing.
- **Hidden characters** are named at the top, with the file and the line, and have a red mark such as `<U+200B>` in the changes. They show nothing or turn the direction of writing, so code can look different from what it does. Those that belong to a word or an emoji, as in Persian, are left alone. The warning stays when all tests pass. You can still accept the change. The name of a new file can't have any.
- **What can run by itself** is named in a project where you have started [code help for Rust](#code-help), because that builds the project in the background: build scripts, macros, `Cargo.toml`, `Cargo.lock`, the choice of a Rust, and everything in `.cargo`. The page says "Some of this can run by itself once you accept it." Files that a build script takes in from elsewhere are not found, and neither are libraries in the project that only a macro or a build script uses.
- **Tests** run when you press **Run Tests**, with pytest or unittest, with testthat for R, and with `cargo test` for Rust. They run what the agent wrote before you have read it, so Chevron waits for you. **Always Run** changes that for one project.
- Tests that fail run a second time without the change, so you can see which ones the change broke and which failed before.
- **Ask Claude Code to Correct It**, or the name of whichever agent made the change, sends it the failures. For an agent that works elsewhere you copy them. That one can also ask `check_proposals` which tests failed. It gets only their names, because messages can hold data.
- Ruff and lintr have a say about the new lines if the project has settings for them. Rust always has.
- **Rust** has to compile first. If it doesn't, the page shows the lines that are to blame, and says whether it compiled before the change. What is built stays in `target/checks` in your project, so the first time takes minutes and the next ones seconds.
- If a change chooses other packages for Rust, the tests use only those that are on your computer already. Chevron doesn't fetch packages that an agent has chosen.

Tests run on a copy of the project, on this computer, and the copy goes away afterwards. Files with passwords stay out of it, and so do data files outside the tests, unless you choose **Copy These Too**. Keys from Integrations and other variables that look like keys are not passed on. Tests end after 15 minutes at the latest.

**On a Mac, the tests are kept in.** They run in the sandbox that macOS brings along, and so does everything that they start:

| They can | They can't |
|---|---|
| Read and write in the copy, and in a folder for temporary files | Read or write any other file of yours, also not the data that the copy leaves out |
| Read the programs and packages they need: R, Python, Rust, Homebrew, and those of the project | Change a program or a package |
| Start other programs, and work together with them | Use the network, not even to reach another program on this computer |
| | Ask other programs for something: open a page, read the clipboard or the keychain, control an app |

- They can still find out whether a file with a certain name exists, but not what is in it.
- Cargo first fetches packages that the project uses already. That happens outside, before any code runs. Building and testing happen inside. If the agent has changed which packages or which Rust the project uses, nothing is fetched.
- `target/checks` in the project stays writable, because Rust builds there.
- Python packages that you installed from a folder of your own (`pip install -e`) are not found, except for the project itself.
- Some tests need more, such as a database, a web server or a cluster with `makePSOCKcluster`. If any fail, **Give Them Access** runs the tests of this project without the sandbox from then on, as if you ran them yourself. **Keep Them In** takes that back. The audit log says for each run what the tests could reach.

**On Windows and Linux there is no sandbox yet.** Tests can use the network and all your files there, just as if you ran them yourself. The page says so before you press **Run Tests**.

How far the sandbox is tested: with the real R, Python and Rust on a Mac with macOS 27. The tests try to read, write and connect to what they shouldn't, and also run ordinary ones. Apple calls the program behind it, `sandbox-exec`, outdated, but still ships it. If it is gone one day, tests don't run at all until you give them access.

Projects on a server aren't checked. R tests have to be in `tests/testthat`, and Rust needs a `Cargo.toml` in the project's own folder. Tests of Rust may take up to 30 minutes with everything they build.

### History

**Show or Hide History** in the menu lists every proposal: who made it, for which task and why, what the checks said, and what you decided. Click one to see the change again, also if you rejected it. A task on the board leads to its own part of the list.

An agent gets the last decisions about a task when it takes it, so that it doesn't propose again what you rejected.

The history stays on this computer, in `%LOCALAPPDATA%\Chevron\History`, or `~/.local/share/chevron/History` on a Mac and on Linux. There is one file for every month, and Chevron never deletes any. Passwords, keys and labelled personal numbers are taken out before a change is written down. What was decided before December 2026 isn't in it.

**The own tools of an agent that you start elsewhere don't go through Chevron.** Claude Code, Codex and Copilot can then also read files and run commands by themselves, including data files. You can start Claude Code without those tools, so that it has nothing but Chevron's:

```
claude --tools=
```

**What is tested:** the real Claude Code, GitHub Copilot and VS Code add Chevron to their lists, and Claude Code connects and gets the tools. `scripts/test-agents.sh` repeats the first part with lists of its own. For the window, the tests use pretend agents with Chevron's real tools. The real Copilot answers Chevron's greeting over ACP, and the real Claude Code gets Chevron's tools and no others, and starts no hooks from your settings: `cargo test worker::real -- --ignored`. That was not tried with hooks of plugins. Neither had an account in these tests, so no agent has worked on a real task yet. Codex can't work in the window, and it hasn't been tried elsewhere, because it isn't installed here.

Any other agent that speaks MCP can start `chevron mcp <folder>`. Without a folder, it uses the one the agent works in.

## Requests

**Requests** (Ctrl+Shift+R) is where work begins. Somebody describes a problem, requirements are drafted from that, the business owner decides about each one, and what is approved becomes tasks on a [board](#board).

The questions and the rules for drafting and approving are not part of Chevron, because every organization has its own. They are written in R, in a folder that you choose the first time, together with the R that runs it. Chevron starts nothing in it before you agree. Without such a folder, only this page has nothing to show.

**What the folder needs:** the questions in `config`, and the rules in `R`, with at least `instrument.R`, `storage.R`, `review.R` and `plan.R`. [chevron_requests.R](assets/run/chevron_requests.R) shows which functions Chevron calls. One of them reads the settings, and its name ends in `_config`. Keys in your environment variables are not passed on. If your model needs one, put it into an `.Renviron` file, which R reads by itself.

1. **Ask.** There is one question on each page. **Finish Later** keeps what you wrote on this computer.
2. **Draft.** A model on this computer writes the requirements. Without one, fixed rules do, and the page says so.
3. **Decide.** Confirm or reject each requirement, reword it if you like, and say how to tell that it is met. One that nobody asked for says so, and needs a decision of its own. Whoever asked can't approve their own request. If somebody else changed the request meanwhile, nothing is saved before you have seen that.
4. **Plan.** After the approval, a plan is written. Put it on the board of the open project or of a new one.

**On the board**, the plan is an epic with its specification, and each step is a task. A question that work waits for becomes a task for a person, and agents can't take it. Each task names the requirements it is for, such as `RQ-20261225-101500-3fa9/REQ-003`. Agents are told to begin the names of their tests with the requirement, and the history says which requirement a change was for. The page of the request shows the tasks of each requirement, how far they are, and which requirements have none.

**For the release**, what was approved goes into the project together with the tasks:

| File | For | What is in it |
| --- | --- | --- |
| `delivery/<request>.json` | Whoever checks the app before a release, or a program that does | The approved requirements with all checks, byte for byte as they were approved |
| `tests/testthat/test-agreed-<request>.R` | Agents and developers | The examples that agents may see, as tests |

- If the request changes earlier ones, their files come along, because their checks still count. Examples that no longer count leave the tests.
- The page of the request says whether the approved file is there and unchanged, and can put it back. Chevron doesn't check the app against it.
- If your rules write no such file, only the tasks go into the project.

**What is approved stays as it is.** To change something, press **Ask for a Change**. That is a new request, which names the old one.

**How to tell that it is met.** Each requirement needs at least one check: an example with its right answer, or a question that a person answers before the release. **Done when** shows them, and **Change the Checks** opens them:

- An example says what is worked out, from which values, what the right answer is, and how far it may be off. Values are typed like `Hours = 45`, one on each line. Make them up, and use nothing about real people.
- **Agents may see this example** decides whether agents get it as a test. Without the tick, it is only used to check the finished app, so nobody can write the answer into the code. The page says when agents can see every example of a calculation.
- The rules read what you typed, and not Chevron. If something isn't clear, nothing is saved, and the reason is next to that check. Changed checks have to be saved before the approval, so that you see how they were read.
- **Earlier Requests** is where you choose the request that this one changes. All checks from there still count until you tick those that don't.
- An approval is refused if a requirement has no check, if it quotes or names the person who asked, or if an example contradicts one that still counts. The reason stays on the page.
- If somebody else changes a requirement while you work on it, Chevron keeps what you wrote and asks which of the two you want.

If your rules have no checks, the page only shows what was drafted.

**What agents see:** the name, the tasks, the approved and rejected requirements with their notes, and the open questions. They don't get the request itself, or an example that is meant to stay hidden from them. No agent in Chevron can read `delivery/<request>.json`, no test that Chevron starts for an agent gets a copy of it, and proposals to change it or the agreed tests are refused. Chevron leaves out a summary, a rejected requirement, a note or a question that quotes or names the person who asked. An approved requirement stays word for word, though. If your rules don't refuse one that quotes somebody, reword it before you approve.

**Limits:**

- Names are typed and not checked. On one computer, one person could ask and approve under two names.
- The rules run with your rights, like any other R code. Chevron doesn't let them use a model on another computer, but it can't see what else the code in that folder does.
- Hidden examples are hidden by Chevron, and not by the file. An agent that works in a terminal can open it like any other file. So could a test that an agent wrote, because tests run with your rights. Look at what new tests read before you run them.
- There is no lock on the files. If two people or programs save the same request within the same moment, the later one wins.
- Requests are files in the data folder that the rules name. Chevron doesn't send them to anyone and doesn't make copies.

**How far this is tested:** with the R rules of one organization on macOS 27, also those with checks, and with made-up requests. These rules read typed checks, and find the same earlier ones as Chevron. One of the requests was drafted and planned by a 9B model on the same Mac, which took about two and a half minutes. Nobody has used it for a real request yet, and it has not been tried on Windows or Linux.

## Board

Each project has a board with milestones, epics and tasks. It is made for work that you share with agents.

- A **milestone** is a result that people can use, with a date if you like. An **epic** is a part of the work. A **task** is what one person or agent does in one go, and it says how to tell that it is finished.
- The plan starts with the project. "What should be ready first?" in the New Project window becomes the first milestone, and the board opens. An agent that you have switched on proposes the epics and tasks for it right away, unless you switch that off in the same window.
- Add a task in the first column, or press Ctrl+T. Drag tasks from column to column.

**Let an agent plan.** You say what you want in one sentence, or nothing at all, and accept what comes back.

| What you want planned | Where |
| --- | --- |
| A project with an empty board, or with milestones but no tasks | **Plan with Claude Code** on the board |
| One milestone or epic | Choose it, then **Ask Claude Code to Plan It** |
| What comes next | **Plan…** at the top of the board, or the command **Plan with an Agent…** |

This starts a conversation of its own, and the board shows how far the agent is. It reads the README, the code, the board and what Memory Alpha knows, and sends one plan. Untick what you don't want, then press **Add … to Board**. Nothing is on the board before that. **Ask for Changes…** leads to the conversation, and the new plan takes the place of the old one. If the agent has a question instead of a plan, the question is on the board. The first time, Chevron asks which agent should do it.

**One page for each epic.** Choose an epic and press **Write Specification**. The page asks what the epic is for, what it does, what it leaves out and what is still open. An agent gets the page with every task of the epic, and is told to ask you about questions without an answer. **Ask Claude Code to Write It** puts a request for the page in the agents' column, and you send it. It is a Markdown file such as `board/FS-3-spec.md`.

**Work on a task with an agent.** Tell a connected agent which one. The page of a task has the words for it.

1. It takes the task. Nobody else can take the same one, and a task that waits for another one can't start.
2. Its changes arrive together under the name of the task. The task's page shows what it says about its progress.
3. It hands the task over in the **Review** column. Only you can move it to **Done**.

Agents that you start elsewhere can propose plans, too. The tests for all of this use a pretend agent with Chevron's real tools. No real agent has planned a project in them.

**The files.** Every item is a small Markdown file in the project's `board` folder, such as `board/FS-4.md`. The board therefore goes along when you share the project or push it to GitHub, and people without Chevron can read it. It stays behind when you deploy an app.

## All projects

**All Projects** (Ctrl+Shift+K) shows every project in one place, wherever its plan is kept: in Chevron, Azure DevOps, TeamDynamix or Wrike.

- **Projects** has a line for each one, with its progress, its next milestone, and what waits for you. Click a line to open its board.
- **Board** shows the tasks of all projects together. Drag a card to change its state. **Only Mine** shows the tasks with your name.

**Bring plans in.** Choose **Add Projects…**, then the service, sign in once, and tick what you want. Each plan becomes a project in Chevron, with the same board as any other. To use a plan for a project that you have already, choose **Connect a Plan…** on its board.

| Service | What you can choose | What you need to sign in |
|---|---|---|
| Azure DevOps | Projects, the boards of teams, saved queries | A personal access token for one organisation, with the scope Work Items: Read & write |
| TeamDynamix | Project plans, card walls | A token from your company account, which lasts one day. For longer, a service account, or the BEID and key from your administrator. |
| Wrike | Projects, folders, spaces | A permanent access token |

Windows keeps these keys in the Credential Manager, and a Mac in the keychain. On Linux, Chevron forgets them when you close it.

**What it becomes.** Work becomes tasks. What holds tasks together becomes an epic, or a milestone if it holds epics. Finished work comes along if it is not older than 90 days, or all of it if you like.

**Staying in step.** Chevron asks for news when you open a board or All Projects, at most every ten minutes, and whenever you press **Update**. If the same thing has changed on both sides, the service wins, and a comment on the card says what was here before. A description that you changed is kept.

**Sending changes back.** Nothing goes back by itself. **Send Changes…** lists what is different here, and sends what has a tick:

| Goes back | Stays here |
|---|---|
| State, title, due date | People, descriptions, "Done when", comments |
| New tasks, with their description. Not to TeamDynamix. | Removing a task, which only takes it off your board |

- New tasks start without a tick, because some are only meant for you.
- If somebody has changed the same thing there meanwhile, Chevron doesn't overwrite it.
- Agents can work on tasks and propose new ones, but they can't send anything to a service.
- A change with a password or a patient's number in it is refused.
- TeamDynamix knows only percentages in a plan, so work that has started counts as 50%.

**How far this is tested:** against pretend servers on the same computer, built from the public documentation. It has not been tried with a real account of any of the three. TeamDynamix is the least certain, because parts of its documentation could not be looked up.

## Integrations

**Integrations** (Ctrl+Shift+I) keeps the keys for your scripts and for the services that Chevron uses. R and Python find them in their environment. Coding agents get neither the keys nor the names of the variables.

| Kind | What you enter |
|---|---|
| API Key or Token | The key, and an address if your scripts need one |
| User Name and Password | Both, and the server if your scripts need it |
| OAuth | The provider's address, the client ID and the scopes. Then you sign in with your browser. |
| Other Variables | Any names and values. You can paste all lines of a `.Renviron` or `.env` file at once. |

Each one is on in the projects you choose, or in every project. The sheet shows the code that reads it:

```
key <- Sys.getenv("REDCAP_API_KEY")     # R
key = os.environ["REDCAP_API_KEY"]      # Python
```

A change reaches R and Python with the next run, and they keep running.

**Where the keys are.** Windows keeps them in the Credential Manager, and a Mac in the keychain, both under your account. Chevron's own settings hold only the names. On Linux, Chevron forgets the keys when you close it. When Chevron starts after an update, a Mac may ask once for each key whether Chevron may use it, because Chevron isn't signed by a developer whom Apple knows.

**OAuth.** Register `http://localhost:17010/callback` with the provider, as a redirect for a desktop app. Chevron uses PKCE. It gets a new token before your code runs if the old one has run out or is about to. During a run the token stays the same. **Sign in as the app, and not as a person** is for scripts that run without a person, if the provider allows it.

**What keeps the keys from agents**

- None of the tools for agents opens this page or runs your code.
- Before a file or a text goes to an agent, Chevron looks for every key it keeps, also as it is written in a web address or in base64, and takes it out.
- A file with such a key can't be pushed to GitHub, shared with the team or deployed. If the key has fewer than 12 characters, Chevron only warns you, because it could be part of an ordinary word.

**What Chevron can't prevent**

- An agent with a terminal of its own works under your account. It could ask Windows for the keys. Start it with [nothing but Chevron's tools](#agents).
- Your scripts do get the keys. Read a script from an agent before you run it.
- A key with fewer than six characters can't be told apart from ordinary text, so Chevron doesn't look for it.
- On a Mac and on Linux, agents talk to a program of their own that doesn't know your keys. It only takes out lines that look like a password or a key.

**How far this is tested:** OAuth has only been tried with a pretend provider on the same computer, not with Microsoft, Google, GitHub or any other. The tests keep keys in memory. `cargo test a_key_is_really_kept -- --ignored` uses the real keeper with a made-up key, and takes it out again. That has passed on a Mac, and has not been run on Windows yet.

## What may leave this computer

Everything that Chevron sends to an agent, to the team's folder, to Posit Connect, to GitHub or to a service with plans is checked by one library, in the folder `dataflow`. In short:

- Agents never get [requests](#requests), only the tasks and requirements that come from them.
- Agents never get data files or results. They get code and text without passwords and without numbers that point at a person.
- Data goes to the team, to a server or to GitHub only if you chose it. Files with passwords or keys never go.
- Files that come from a server with **Download…** follow rules of their own, and are in the same list.
- Every key from [Integrations](#integrations) is looked for by its exact value.
- Azure DevOps, TeamDynamix and Wrike get only the changes you ticked, never a file.
- **What Left This Computer…** in the list of commands shows what went where, and what was refused.
- An organisation can make the rules stricter in `defaults.json`.

It can't recognise people's names in a text. [dataflow/README.md](dataflow/README.md) has the full table, the rules and the limits.

## Audit log

If somebody may ask later who did what and when, turn on the audit log: select **Show or Hide Audit Log** in the menu, then **Turn On Audit Log**. From then on, Chevron writes down what happens in it, in an SQLite database of its own. It is off until you turn it on, and **Audit log on** at the bottom of the window shows that it is on.

![The audit log with a morning's work: code, an agent, files, a commit and something that was refused](docs/images/audit-log.png)

| Written down | Examples |
|---|---|
| Files | Opened, saved, created, moved, copied, binned, shared, searched, replaced in many files. Uploads and downloads, with what didn't come along and why. What was opened or saved has its size and SHA-256, and saving also the number of changed lines. |
| Code | What ran, with its text, the program and the file, and whether it worked, failed or was stopped. Which terminals and programs in them were started. Tests of what an agent proposed. |
| Agents | What they were asked, answered, did and proposed, each use of a tool of Chevron, and what you decided. Which model they used, if it is one from Microsoft Foundry or one of Chevron Agent. Why one was not asked. |
| What left this computer | The same as under [What may leave this computer](#what-may-leave-this-computer), also what was refused |
| Git | Commits with their number, message and files, pulls, pushes and switches |
| Boards and requests | What changed on a board, specifications that you started, requests, decisions, approvals and plans |
| Settings and sign-ins | Each setting with its old and its new value, and where you signed in: also GitHub with a key, Microsoft Foundry, and models for Chevron Agent |
| Commands and projects | Every command, projects that were opened or closed, connections to servers that were made or lost, the start and the end of Chevron |

Each entry also has the time to the millisecond, the user or the agent, the account, the computer and the version of Chevron. Click an entry to see all of it. You can search, choose one kind of entry or a time, and **Export…** saves everything that fits as a table for Excel.

A project on a server is in the log under the name of the server and its folder, such as `ssh://lab/home/ana/flu`. An agent that works there uses Chevron's tools through the window, so all of it is in the same log.

**What isn't in it:**

- What other people or programs do on a server.
- What you type in a terminal, and what a program there does.
- What code prints, and which files it reads or writes by itself. If code fails, the log says so, but not what the error said, because an error can quote data. The same goes for tests that can't run.
- Passwords, keys and labelled personal numbers. They are taken out first, as for agents. Names of people in code, questions or answers are not recognised, and stay.
- What other programs do with your files. Chevron only notices if a file is open.
- The own tools of an agent that you start elsewhere.
- Texts of more than 20,000 letters are cut. Their full size and SHA-256 are kept.

**Nobody can change it unnoticed.** Chevron only adds entries, and the database refuses to change or delete one. Someone who gets around that breaks the chain: each entry has a seal, which is a SHA-256 of the entry and of the seal before it. **Check for Changes** goes through all of them, and names the first one that is wrong or gone. Someone who may write in the file could still make all seals anew. To rule that out, note the number and the seal that the check shows somewhere else, such as in an email to a colleague.

You don't need Chevron for this check. This does the same in Python:

```python
import hashlib, json, sqlite3, sys

before = ""
for number, *texts, seal in sqlite3.connect(sys.argv[1]).execute("SELECT * FROM entry ORDER BY number"):
    entry = json.dumps([number, texts], ensure_ascii=False, separators=(",", ":"))
    if texts[-1] != before or hashlib.sha256(entry.encode()).hexdigest() != seal:
        sys.exit(f"Something is wrong at entry {number}.")
    before = seal
print(f"All entries fit. The last one is {number} with the seal {seal}.")
```

**Where it is:** `%LOCALAPPDATA%\Chevron\Audit Log\audit.sqlite`, or `~/.local/share/chevron/Audit Log/audit.sqlite` on a Mac and on Linux. There is one for each user of a computer. All windows write into it, and so do agents that use Chevron's tools elsewhere. Chevron never deletes anything from it and sends it nowhere, so copy it if you have to keep it for years. On a Mac and on Linux, only you can read the file.

**For an organisation:** `{"audit": "always"}` in `defaults.json` turns it on for everyone who uses this copy, and nobody can turn it off in the window. A mistake in that file counts as a yes. This doesn't stop somebody who can change `defaults.json` or the database.

If the log can't be written, for example because the disk is full, Chevron says so, keeps up to 10,000 entries in memory and tries again every five seconds. Your work goes on in the meantime. What is still waiting when Chevron closes is lost.

Chevron uses the SQLite that Windows 10 and later, macOS and nearly every Linux bring along, so there is nothing to install. **How far this is tested:** in Chevron's window with made-up work, and with the real program for an agent, on a Mac with macOS 27. On Windows and Linux, only the tests have run. For servers, GitHub with a key and Microsoft Foundry, only with pretend ones.

## Projects

**New Project…** asks for a name, one sentence about it, what should be ready first, and a kind: R, Python, [Rust](#rust), a [scientific app](#scientific-apps), empty or [from GitHub](#github). For all but the last it shows every folder and file it will create, writes only those and starts no program.

| Created for R and Python | What belongs there |
|---|---|
| `data/raw` | Original data. Never edit it. |
| `data/clean` | Data made by the scripts. |
| `scripts` | Numbered in the order they run. |
| `output` | Tables and plots. The scripts can make them again. |
| `README.md` | Your sentence, and a list of the files that keeps itself up to date. Memory Alpha and agents use it as the project's description. |
| `docs/user-guide.md` | The [guide](#readme-and-user-guide) for people who use the result |
| `AGENTS.md` | What every agent has to know before it starts |
| `board` | The first milestone, if you named one. |
| `.gitignore` | Keeps `/data/` out of git and out of Memory Alpha. |

A Python project also gets a `requirements.txt`.

Projects go into `Projects` in Chevron's own folder. That is the folder the program is in, or this folder while you build it from source. If Chevron is installed where programs usually go, such as `Program Files` or `/usr`, or if it is an app on a Mac, it uses `Chevron` in your home folder instead. **Change…** in the New Project window picks another folder.

The project's name at the top of the files opens a list of all projects. The one you choose gets a tab [beside those that are open](#several-projects-at-once).

## Rust

A project of the kind **Rust Program** has a library with its tests, and a program that uses it. It works at once: the example adds up the visits of three made-up clinics.

![The page App of a Rust program, with its code, its tests and the program](docs/images/rust.png)

The page **App** (Ctrl+Shift+A) is there for every project with a `Cargo.toml` in its folder, also for one that you have already.

- **Check** runs all tests with Cargo. If one fails, or if the code doesn't compile, the page shows the message and the line. One click asks your agent about it, without the messages of the tests, as those can hold data.
- **Run** builds the program and runs it in the terminal. In a file that ends in `.rs`, Ctrl+Shift+Enter does the same. Save first, because Rust builds what is on disk.
- **Build for Others** makes the fast version in `target/release`.
- A workspace with several packages shows all their programs. Those that need extra features are left out.
- What an agent proposes is [checked](#checks-before-you-review) with the compiler and the tests, as for R and Python.

**What you need:** [Rust](https://rustup.rs), which needs no administrator. A new project uses no packages of others, so nothing is downloaded.

[Code help](#code-help) works in its files as well, once you have allowed it for the project.

**What it can't do yet:** there is no debugger for Rust, and no session that runs single lines. Projects on a server have no such page.

**How far this is tested:** with the installed Rust 1.100 on Windows, from a new project to the program for others. On Linux and on a Mac with Apple silicon, automatic tests make a new project, check it and run it.

## Scientific apps

Research is often finished in R or Python, and then somebody writes it again for the people who should use it. The two drift apart, and nobody notices. A project of the kind **Scientific App** keeps one calculation from the research to the people who use it.

![The page App, with a line from the research to the shared data, and one button to press next](docs/images/app.png)

| Part | What it is |
|---|---|
| Research | The method in R. It decides what is right, and writes down what it finds. |
| Core | The same calculation in Rust, with a test that compares it with R |
| App | One page for people, in a browser or in a window of its own, and a server that also answers other programs |
| Shared Data | A description of each table that the app relies on: where it is, who keeps it and which columns it has |

The page **App** (Ctrl+Shift+A) shows these four from top to bottom, and has one strong button for what comes next.

- **Run estimate.R** runs the research in the usual session, below the page. If you change the method later, the page says that R has to run again.
- **Check** runs all tests with Cargo. "It finds the same as R" is the sentence to wait for. If the numbers differ, the page shows both, with the line of the test. You can hand that to your agent, which gets the names of the tests but not the numbers.
- **Open in Browser** builds the page, starts the server and opens the page. **Open Window** shows the same page as a program of its own. **Start Server** is for other programs, which ask at `/api/estimate`.
- **Build for Others** puts the window into the folder `desktop`, with everything it needs.
- **A table that stops fitting its description** is marked in red here, and the server refuses it.

The project starts with a small example that works: visits before and after a change, with their difference and how sure it is. Its numbers are made up. Replace the method in R first, then the core. `README.md` and `AGENTS.md` in the project say how, for people and for agents.

**What you need:** [Rust](https://rustup.rs), which needs no administrator, and R. Chevron says what is missing and helps to get it. The first build downloads libraries from crates.io and takes some minutes.

**How it is made:** the page uses [Dioxus](https://dioxuslabs.com) 0.7, the server [Axum](https://github.com/tokio-rs/axum), and tables are read with [Arrow](https://github.com/apache/arrow-rs). All of it is plain Rust in your project, and works without Chevron. Polars isn't included, because it can only be built with a C compiler. The project's README says how to add it.

**What it can't do**

- The server has no sign-in, and answers only programs on the same computer until `HOST` says otherwise. Put it behind something that has a sign-in before others can reach it.
- Posit Connect doesn't run programs like this one, so **Deploy** can't publish it.
- Chevron looks at the first line of CSV files. The columns of Parquet files are only checked by the server.
- The page builds without `dx`, the tool of Dioxus. That is not a way that Dioxus describes.

**How far this is tested:** on Windows, the example was built and used as a page, as a server, and as a window, also from the folder `desktop`. Security software may stop the build of the page, because Rust starts many small programs that it has just built: on one laptop it removed two of them. If you see "Access is denied" there, ask whoever looks after your computer. For that reason, the page has not been built on Windows with the latest settings of the project. The window has not been tried on Linux, where it needs the packages for WebKitGTK, or on a Mac. No real method has been moved into such a project yet.

## README and user guide

Every project has both. The README is for people who work on it, and the user guide is for people who use the result and never see the code. **Guide** (Ctrl+Shift+U) shows them as pages.

**Agents write them, you decide.** `AGENTS.md` tells every agent that a change is finished only when both texts are right again, and how to write them: in numbered steps, with the names as they are on the screen, and with pictures. Agents in the window get this with your first question. Codex and Copilot read the file by themselves, and so does Claude Code from version 2.1.277. Change the file as you like. If a project has a `CLAUDE.md` or `.github/copilot-instructions.md` instead, Chevron uses that.

**What Chevron does by itself**

- It keeps the list of files in the README up to date. The description of each file is the first sentence of the comment at its top. Delete the line above the list to write it yourself.
- It says what is missing: a picture, a file that a link points to, or a guide that is older than the code.
- When you review a change to the code, it says whether the README and the guide stay as they are. One click asks the agent about them.

**Pictures.** The guide shows a place for each picture that is missing, with a description of what it should show.

1. Press Windows+Shift+S, or Ctrl+Shift+Cmd+4 on a Mac, and select the part of the screen that matters.
2. In the guide, press **Paste Picture**. You can also choose a PNG file, or take the last plot from R or Python.
3. Check that the picture shows made-up data only, and press **Add to Guide**.

**For people without Chevron**, **Save as Web Page…** makes one file with all pictures in it. It opens in every browser and loads nothing from the network.

**A list of contents** can link to sections, such as `[How to run code](#how-to-run-code)`. The names are those that GitHub uses, and the links work on the page, in the web page and on GitHub.

**For a project that you have already**, press **Start the Guide**. Files that exist stay as they are.

**What it can't do:** Chevron doesn't take pictures of your app by itself, and it can't tell whether a sentence in the guide is still true. It only sees that the code is newer. The guide works for projects on this computer.

## GitHub

Chevron works with github.com and with GitHub Enterprise. It uses the Git that is installed on this computer.

**Start from a repository.** Choose **From GitHub** in the New Project window, and paste the address of the repository's page. `team/project` is enough for the server you used last. You get every file and the whole history. If the project has no board yet, the first milestone goes on a new one.

**Publish a project.** On the Git page, choose **Start a History**, commit, and then **Publish to GitHub…**. Chevron opens the page where you make the repository, and you paste its address.

**The Git page** (Ctrl+Shift+G) has everything else:

- Tick the files for a commit, and open a file to see its changes. If the changes came from a task on the board, its name is suggested as the message.
- **Pull** and **Push** say how many commits are waiting. Other branches are under **Branch**.
- If a pull changes the same lines as you did, the page lists those files. Decide in the editor and commit, or go back to how it was.
- Chevron never overwrites what is on the server.

**Connect with an SSH key.** **Connect GitHub…** in the menu with the three dots connects github.com or your GitHub Enterprise once, and from then on Git copies, pushes and pulls there without a sign-in.

1. Enter the server the way it stands in the browser, such as `github.example.org`.
2. The sheet lists the keys of this computer. If GitHub doesn't know one of them yet, press **Copy** and then **Open the Page for Keys**. There, choose **New SSH key** and paste it. Without a key, **Make a Key…** makes one.
3. Press **Connect**. Chevron greets the server and shows the account that answers.

Only the public half of a key is ever copied. The private half stays where it is, and Chevron doesn't read it.

- Projects that have a web address (`https://…`) from a connected server go over SSH as well. Chevron tells Git so for each command, and changes neither the project's settings nor yours. **Disconnect** brings the old way back.
- If your organisation uses single sign-on, choose **Configure SSO** beside the key on GitHub's page, and authorise it.
- If your key has a passphrase, Chevron asks for it, and remembers it until you close Chevron if you like.
- Git uses the SSH program of your system, unless you have told it to use another one.

**Without a key**, Git opens a window of its own when it needs you to sign in, and remembers you. Chevron never sees that password.

If Git doesn't know your name and email address yet, the first commit asks for them, and they apply to all your projects.

**Projects on a server.** The Git on that server does the work, and what you commit stays there until you push. For a pull or a push there are two ways:

- If the place is connected here with a key, Chevron uses that. Git on the server says what it needs, and the `ssh` of this computer carries it. The key and its passphrase never get to the server, and the server can only ask for the repository that you see on the page.
- Otherwise the account on the server signs in by itself, with a key or a password that it has there. It can't ask you anything.

If the account on the server has told Git which SSH program to use, Chevron leaves it at that. Large files with Git LFS need the second way. A project on a server that contains other repositories gets only its own files with a pull.

**Before anything leaves.** A push sends every version of every file in your commits, and people keep what they already have. So Chevron looks at all of them first:

- Files for passwords or keys, such as `.Renviron`, can't be committed here. If a commit from elsewhere contains one, Chevron doesn't push.
- Files that may hold data are not ticked, and neither are files with a line that looks like a password. If a commit contains one, Chevron shows its name before the push and asks.

Commits made in a terminal are checked too when you push them here. A push from a terminal is not.

**Projects that start programs.** A project's own Git settings and hooks can start programs on your computer. Chevron lists them and waits for your yes before it uses Git in that project.

**How far this is tested:** with the real Git, against a pretend server in a folder on the same computer: copying, committing, pushing, pulling, publishing, and changes to the same lines. A pretend SSH program carried some of them. The installed Git, `ssh` and `ssh-keygen` accept what Chevron tells them, but no test connects anywhere. So neither signing in nor an SSH key has been tried with github.com or GitHub Enterprise. A list of your repositories, issues and pull requests are not included.

## Explorer

The explorer shows every folder on this computer, on shared drives and on [your servers](#servers). It also takes the place of the system's windows for opening and saving. If a project on a server is in front, it begins there.

- Type to filter the folder. Type or paste a path to go there.
- Drag files onto a folder, or use Cut, Copy and Paste. F2 renames, and Ctrl+Z takes back the last change.
- Nothing is replaced without asking. A copy gets a new name instead.
- Delete puts files into the Recycle Bin, or into the Trash on a Mac and on Linux. On a Mac, the keys are Cmd+Delete, as in the Finder. On a drive without one, such as a shared drive, the files stay where they are: Chevron never deletes anything for good.
- **Open as Project** in the bottom row opens the folder you are looking at.
- The name of the computer above the files is a menu with all computers and places. A narrow window shows them only there.

## Shared projects

A team can work in the same project. There is no server: the projects are ordinary folders in a place that everyone can open, such as a shared drive. **Team Folder…** in the list of commands sets that place.

- **Share Project with Team…** copies a project there. It lists what goes and what stays. Data and results stay with you unless you decide otherwise.
- Chevron shows who else is in the project and which file they have open.
- When two people change different lines of a file, saving combines both. When they change the same lines, Chevron asks. **Keep Both** saves your version beside theirs.
- To show who is there, each Chevron keeps a small file in `.chevron/people` inside the project. It holds your name and the name of the open file, and goes away when you leave.

Changes appear after about eight seconds, not letter by letter. Everyone who can open the folder can read the projects in it.

**A folder for everyone.** To give every copy of Chevron the same team folder, put a file named `defaults.json` next to the program. On a Mac, the program is inside `Chevron.app`, so the file belongs in the folder `Chevron` in your home folder instead.

```json
{ "team": { "windows": "S:/Team/Chevron Projects", "macos": "/Volumes/Team/Chevron Projects", "linux": "/srv/team/Chevron Projects" } }
```

Chevron makes the last folder in that path when the first project is shared, and nothing above it. Anyone can choose another folder, or none.

## Deploy to Posit Connect

The **Deploy** button appears at the top as soon as a project has something that Posit Connect can run:

| In the project | Recognised by |
|---|---|
| Shiny in R, Plumber | `app.R`, `server.R`, `plumber.R` |
| Shiny in Python, Streamlit, Dash, Gradio, FastAPI, Flask | The Python file that makes the app |
| Quarto, R Markdown | Each `.qmd` and `.Rmd`, or `index.qmd` with `_quarto.yml` |
| Finished pages | `.html` |

Notebooks can't be deployed yet.

1. The first time, enter the address of your server and an API key. You make the key on the server, under your name. Windows keeps it in the Credential Manager, and a Mac in the keychain. On Linux, Chevron forgets it when you close it.
2. Chevron lists every file with a tick if it goes. Code goes. Files that may hold data stay until you tick them, and files with passwords or keys never go. A list below the files says what could go wrong, such as code that reads a file which stays behind.
3. Nothing leaves this computer before you press **Deploy**. A new app can only be opened by you, until you decide otherwise on the server. The next time, the button says **Update** and replaces the same app.

**Automation.** "Automate Posit Connect…" in the list of commands offers two ways to use the same connection without the window:

- **In your scripts.** A switch gives the address and key to R and Python as `CONNECT_SERVER` and `CONNECT_API_KEY`, the names that Posit's own packages look for. It is off, and each project has its own switch. The key goes to the session, never into a file.
- **On a schedule.** `chevron deploy <folder>` deploys without a window, for the Task Scheduler or a build server. It uses the key that Windows keeps, or the same two variables. The first time, use the Deploy button or name the app with `--content`. The command sends the files you chose in the window. If there is anything you would have to decide, it stops and says so.

```
chevron deploy "C:/Projects/Flu Watch" [--file app.R] [--content <id of the app on the server>]
```

On a Mac, the program is `Chevron.app/Contents/MacOS/Chevron`.

**Packages.** For R, the server gets the list of packages your code uses, with the versions installed here. They have to be installed on this computer, from CRAN, Bioconductor or GitHub. For Python, `requirements.txt` counts. Without one, Chevron makes a list from your imports for the upload. It asks you about packages it does not know, because anyone can publish a package under the name of your own file.

Chevron finds all of this in the folders of R and Python, and starts neither. It talks to the server over Windows' own web connection, which uses your organisation's proxy and certificates. On a Mac and on Linux it uses `curl`.

**How far this is tested:** against a pretend server on the same computer, not yet against a real Posit Connect.

## Memory Alpha

What you learn in one project helps with the next. Chevron reads your projects and your notes. When you give an agent a task, it adds the few passages that fit. It is off until you turn it on.

**Notes** are ordinary Markdown files in one folder, which can be an Obsidian vault.

- `[[Name]]` links to another note or to a project. Type `[[` to choose from a list.
- `#tag` groups notes. Opening a tag shows its notes.
- A link to a note that does not exist yet starts that note.
- **Keep as Note…** under an agent's answer saves it for every later project.

**The page** has a search over everything and two maps. **Links** shows projects, notes, tags and notes you have not written yet. **Clusters** shows which projects belong together. Every project in Chevron's `Projects` folder is included by itself.

### Clusters and the small world

- **Ties.** Two projects are tied when they are about the same things, or when a note links to both. Resemblance is the cosine of their tf-idf word weights. Each project is tied to at most the three it resembles most, if the resemblance is 0.1 or more. Common words and words found in most programs don't count.
- **Clusters** come from the Louvain method: the best of ten runs. Each cluster is named after the words its projects share.
- **Small world.** From 12 connected projects on, Chevron measures clustering and the average number of steps between projects. It compares both with 100 random networks in which each project keeps its number of ties.

| Result | When |
|---|---|
| Small world | Fewer than 5 of the random networks are as clustered, the index is above 1, and the steps are at most twice those by chance |
| Clusters far apart | As above, but with more steps |
| No more than chance | Everything else |

The index is (clustering / clustering by chance) / (steps / steps by chance). Networks built from resemblance tend to be clustered, so the result describes your projects and proves nothing. `cargo test network` checks the measures against the published ones for Zachary's karate club.

**What an agent gets** for a task:

1. Up to five passages: the best matches from other projects, a note about the project each one comes from, and up to two notes that link to the project you are in.
2. Once for each conversation, the names of your other projects and one line about each.

The conversation lists all of it under "Shared from Memory Alpha", and each passage opens to show its exact text.

**Every passage has its age**, for you and for the agent. An agent is told that the newer one of two passages that disagree is more likely to be right, and that an old one is worth a check. The age is the date of the file. A project that was copied or cloned yesterday therefore looks new.

**What stays private:**

- Data files are never read. `readable` in `src/memory.rs` lists what may be read, and csv, json, xlsx, txt, log and html are not on it. Neither are files listed in `.gitignore` or the output of notebooks.
- Passwords, keys, Social Security numbers, and labelled dates of birth and medical record numbers are taken out before anything is shared. This is pattern matching. It cannot recognise names, so don't rely on it for patient information.
- Each project has a switch, and so do your notes. An agent sees nothing of a project that is switched off, even if its folder lies inside another project.
- The search runs on this computer. Only an agent that you connected can ask it something.

## Tests

| Kind | How to run it | What it does |
|---|---|---|
| Smoke | `cargo test smoke` | Opens every screen, dialog and command at several window sizes |
| Regression | `cargo test --workspace` | Clicks and types in the real interface, then checks the screen and the files on disk. Also tests the data library. |
| UAT | see below | Photographs every screen of the real app into `uat/`, for a person to review |

On Windows, run `scripts\windows.ps1 uat`, on a Mac `scripts/mac.sh uat`, and on Linux `scripts/linux.sh uat`. To put the pictures somewhere else, set `CHEVRON_SHOTS` to the full path of an existing folder and run `cargo run --features shot`.

`scripts/test-agents.sh` checks the connection with the agents on this computer. It doesn't change your settings for them. On a Mac it stops at VS Code, which keeps its list of servers in a place that the script can't replace.

The Git tests need Git. They use settings and folders of their own, and no network.

`cargo test a_new_rust_program_works -- --ignored` and `cargo test tests_with_cargo -- --ignored` build a small project in `target/rust-check` with the installed Rust, and `cargo test a_new_app_works -- --ignored` a whole scientific app in `target/app-check`. That one needs the network, and takes some minutes the first time. On Linux, `scripts/linux.sh projects` runs all of them, and so does GitHub for every push.

Tests that start real programs, such as R, Python or a shell, are left out of a plain `cargo test`, because security software may report them. `cargo test -- --ignored with_the_installed` runs them. The two with `with_the_installed_ssh` in their names need a `cargo build` before them. They make a key in an empty folder and look for a server that can't exist.

`cargo test checks::tests -- --ignored` runs tests with the installed R, Python and Rust, on a Mac also in the sandbox. One of them needs pytest and Ruff in `target/checks/python`. A sandbox can't start inside another one, so the tests in `src/locked.rs` fail if you run them there.

`cargo test the_real_rules -- --ignored` takes a request through your own rules. Set `CHEVRON_TEST_RULES` to their folder first. It works on a copy, and never touches real requests.

`CHEVRON_FIRST=40` starts the pictures at scene 40, which is where Memory Alpha begins. Its projects are made up, and are written to `target/uat-demo/`. `CHEVRON_LAST=38` stops after scene 38.

`scripts/guide-pictures.sh` copies the pictures of Chevron's own user guide from there into `docs/images`. The last scenes, from `Y0` on, exist only for the guide. Take them by themselves afterwards, with `CHEVRON_FIRST=Y0`, and those of the page **App** with `CHEVRON_FIRST=S0` and `CHEVRON_LAST=T2`. Otherwise something from the scenes before is still on the screen.

## When Chevron uses the network

Only for Posit Connect, GitHub, Microsoft Foundry, Amazon Bedrock, Azure DevOps, TeamDynamix, Wrike, your servers and the OAuth providers you enter, and only once you connect them. Servers that stay connected are the only ones that Chevron goes to by itself when it starts. Cargo fetches the libraries of a Rust project from crates.io when you build or test it, and when code help reads it. Installing code help uses the network too, after you choose Install. Agents use it by themselves. Drafting requirements uses a model on this computer and no network.

## Licence

Chevron is under the [MIT License](LICENSE): everyone may use, change and share it, as long as the copyright notice stays with it.

EB Garamond, Inter and Geist Mono are included under the SIL Open Font License. The licences are in `assets/fonts`. Letters and symbols that they don't have, such as Chinese or Arabic ones, come from the fonts of your computer.
