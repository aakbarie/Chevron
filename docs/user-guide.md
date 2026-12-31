# How to Use Chevron

Chevron is an editor for R, Python and Rust. You write and run code in it, and coding agents can work beside you. Nothing that an agent writes is saved before you have accepted it.

## About this guide

This guide is for people who use Chevron and don't write software for a living. It explains every page of the program, step by step and with pictures. You don't have to read it from start to end: do the [first steps](#first-steps), and look up the rest when you need it.

- Words in bold are names on the screen, exactly as they appear there.
- *Select* means click with the mouse or the trackpad.
- A `+` between keys means: hold the first ones down and press the last one. “Ctrl+S” is for Windows and Linux, and “Cmd+S” for a Mac.
- On most Mac keyboards, keys such as F5 also need the Fn key.
- All pictures show made-up projects. The clinics, people and numbers in them don't exist. They were taken on a Mac, and Windows looks nearly the same.

Agents can read this guide too, so you can ask an agent in Chevron how something is done.

## Contents

### Start here

- [What you need](#what-you-need)
- [First steps](#first-steps)
- [The window at a glance](#the-window-at-a-glance)
- [How to find a file, a page or a command](#how-to-find-a-file-a-page-or-a-command)

### Write and run code

- [How to edit and save a file](#how-to-edit-and-save-a-file)
- [How to read and write Markdown](#how-to-read-and-write-markdown)
- [How to search and replace](#how-to-search-and-replace)
- [How to run code](#how-to-run-code)
- [How to look at a table](#how-to-look-at-a-table)
- [How to look at a map](#how-to-look-at-a-map)
- [How to find a mistake step by step](#how-to-find-a-mistake-step-by-step)
- [How to get help while you write code](#how-to-get-help-while-you-write-code)
- [How to work with reports and notebooks](#how-to-work-with-reports-and-notebooks)
- [How to use a terminal](#how-to-use-a-terminal)
- [How to write a program in Rust](#how-to-write-a-program-in-rust)
- [How to turn research into an app](#how-to-turn-research-into-an-app)

### Work with agents

- [How to ask an agent and let it change your code](#how-to-ask-an-agent-and-let-it-change-your-code)
- [How to use Chevron Agent with a model of your own](#how-to-use-chevron-agent-with-a-model-of-your-own)
- [How to use models from Microsoft Foundry](#how-to-use-models-from-microsoft-foundry)
- [How to use an agent that you start somewhere else](#how-to-use-an-agent-that-you-start-somewhere-else)
- [How to see code, a terminal and agents side by side](#how-to-see-code-a-terminal-and-agents-side-by-side)
- [How to check what agents did and what left this computer](#how-to-check-what-agents-did-and-what-left-this-computer)
- [What agents can and can't do](#what-agents-can-and-cant-do)

### Plan the work

- [How to work on several projects at once](#how-to-work-on-several-projects-at-once)
- [How to turn a problem into a plan](#how-to-turn-a-problem-into-a-plan)
- [How to plan the work on a board](#how-to-plan-the-work-on-a-board)
- [How to let an agent plan the work](#how-to-let-an-agent-plan-the-work)
- [How to see the plans of all projects](#how-to-see-the-plans-of-all-projects)
- [How to find something in all projects](#how-to-find-something-in-all-projects)

### Keep it safe and share it

- [How to keep keys and passwords out of your code](#how-to-keep-keys-and-passwords-out-of-your-code)
- [How to keep a history and use GitHub](#how-to-keep-a-history-and-use-github)
- [How to connect GitHub with a key](#how-to-connect-github-with-a-key)
- [How to share a project with your team](#how-to-share-a-project-with-your-team)
- [How to work in a folder on a server](#how-to-work-in-a-folder-on-a-server)
- [How to look around on a server](#how-to-look-around-on-a-server)
- [How to upload and download files](#how-to-upload-and-download-files)
- [How to stay connected to a server](#how-to-stay-connected-to-a-server)
- [How to publish an app or a report](#how-to-publish-an-app-or-a-report)
- [How to write a guide like this one](#how-to-write-a-guide-like-this-one)

### Look something up

- [How to change how Chevron looks and behaves](#how-to-change-how-chevron-looks-and-behaves)
- [Commands and shortcuts](#commands-and-shortcuts)
- [Where Chevron keeps things](#where-chevron-keeps-things)
- [What has not been tried yet](#what-has-not-been-tried-yet)
- [If something goes wrong](#if-something-goes-wrong)
- [What the words mean](#what-the-words-mean)

## What you need

| You need | What for |
|---|---|
| Windows 10 or 11, a Mac, or Linux | Everything |
| R or Python | To run code. Requests need R as well. |
| Rust | To write a program in it, or an app from your research. It needs no administrator. |
| Git | To keep a history of your work, and for GitHub |
| Claude Code or GitHub Copilot with an account of your own, or a model for Chevron Agent | To work with an agent in the window |

Only the first one is needed to start. You can add the others later.

[Run it](../README.md#run-it) in the README says how to install Chevron. This takes a few commands in a terminal. If you have never used one, ask somebody who has to do it with you once.

## First steps

These steps take you from an empty screen to a project with a first plan.

1. Start Chevron. It asks **Where to?** and lists the projects that you opened before. The first time, that list is empty.

   ![The start page with the question Where to?, four projects, and a row of buttons below them](images/start.png)

2. Select **New Project…**.
3. In the first field, type a name, such as *Flu Season*.
4. In the second field, type one sentence about what the project is for. Agents read it later.
5. In the third field, type what should be ready first, or leave it empty.
6. Select a kind, such as **R Analysis**. The list beside it shows every file that Chevron will create.

   ![The window for a new project, with a name, a sentence, the kinds of projects and a list of files](images/new-project.png)

7. Select **Create Project**. The project opens, with its files on the left. If you typed something into the third field, you see the board with it.

If you have a folder with code already, select **Open Folder…** instead, and choose it. Chevron changes nothing in it.

What the kinds are for:

| Kind | Choose it for |
|---|---|
| **R Analysis** | Work in R: folders for data, scripts and results |
| **Python Analysis** | The same for Python |
| **Rust Program** | A program that people start. See [Rust](#how-to-write-a-program-in-rust). |
| **Scientific App** | A calculation in R that becomes a page or a program for others. See [research](#how-to-turn-research-into-an-app). |
| **Empty Project** | Anything else. It has only a README and a guide. |
| **From GitHub** | A project that is on GitHub already. See [GitHub](#how-to-keep-a-history-and-use-github). |

## The window at a glance

This is the window with a project, a file and an agent. The numbers are only in this picture, and the table explains them.

![The window of Chevron with sixteen numbers on it, from the project's name at the top left to the line at the bottom](images/window.png)

| | What it is | What you do with it |
|---|---|---|
| 1 | The project's name | Select it to go to another project, or to open one. |
| 2 | The files | Select a file to open it, and a folder to look inside. The + above them makes a new file or folder. |
| 3 | The pages | Each one opens in the middle. Select it again to close it. |
| 4 | The tabs | One for each open file or page. A dot means that something isn't saved. |
| 5 | **Deploy** | Publishes an app or a report. You only see it if the project has one. |
| 6 | **Run File** | Runs the file on the page. You only see it for R and Python. |
| 7 | **Search** | Finds files by name, and commands. |
| 8 | **More** | A menu with the most important commands. |
| 9 | **Split Screen** | Shows code, a terminal and agents side by side. |
| 10 | The page | The file that you work on. |
| 11 | The results | What your code printed and drew. You can type code into the line at the bottom of it. |
| 12 | **Variables** | The tables and values that your code has made. |
| 13 | **Agents** | What agents say, do and propose. |
| 14 | The ring | Shows how the agent is doing. See [the ring and its cloud](#the-ring-and-its-cloud). |
| 15 | The field for your questions | You write to an agent here. It is only there after you have switched one on. |
| 16 | The line at the bottom | Messages on the left. On the right, where you are in the file, and whether the audit log is on. |

What the pages (number 3) are for:

| Page | What it is for |
|---|---|
| **All Projects** | The plans of all your projects in one place |
| **Requests** | Turns a problem into requirements and a plan |
| **Board** | The tasks of this project |
| **Guide** | The user guide and the README of this project |
| **Git** | The history of this project, and GitHub |
| **Explorer** | All folders on this computer and on your servers |
| **Memory Alpha** | Searches everything you know from all projects and notes |
| **Integrations** | Keys and passwords for your scripts |
| **App** | Checks, runs and builds a program in Rust. You only see it if the project has one. |

If a column is missing, somebody has hidden it. Press Ctrl+B (Cmd+B on a Mac) for the files, and Ctrl+J (Cmd+J) for the agents. In a narrow window, there is only room for one of them.

## How to find a file, a page or a command

Everything that Chevron can do is in one list. If you don't know where something is, look there first.

### Find a file

1. At the top, select **Search**, or press Ctrl+P (Cmd+P on a Mac).
2. Type a part of its name.
3. Press Enter to open the first one, or select another.

### Find a command

1. Press Ctrl+Shift+P (Shift+Cmd+P on a Mac). The list of all commands opens. Its first character is `>`.

   ![The list of commands above a page, each with its shortcut on the right](images/commands.png)

2. Type a word, such as `terminal`. The list shows only what fits.
3. Press Enter, or select a command. On the right you see its shortcut, if it has one.

The section [Commands and shortcuts](#commands-and-shortcuts) lists them all.

## How to edit and save a file

1. In the list of files, select a file. It opens on the page, with a tab above it.
2. Type. A dot on the tab shows that something isn't saved.
3. Press Ctrl+S (Cmd+S on a Mac). The dot goes away.

To make a new file, select the + above the files, then **New File…**. Type a name with its ending, such as `load.R`, and select **Create**.

To take back a change, press Ctrl+Z (Cmd+Z).

To see two files beside each other, press Ctrl+\ (Cmd+\\). Press it again to go back to one.

![A script on the left and the project's README on the right](images/two-pages.png)

To rename, copy or delete files on this computer, select **Explorer** on the left. It works like the file window of your computer. What you delete goes into the Recycle Bin or the Trash, and Chevron never deletes anything for good.

If Chevron or the computer stops before you saved, your text isn't lost. Chevron brings it back at the next start.

## How to read and write Markdown

Markdown is text with a few signs in it, such as `#` in front of a heading. READMEs, notes and guides are written in it, and agents answer in it. The names of these files end with `.md`. Chevron shows them as finished pages, without the signs.

### Read a page

1. In the list of files, select a file that ends with `.md`. It opens as a finished page.

   ![A page with a heading, a note, a numbered list and a plot. Above it, Read is selected and Write is beside it](images/reader.png)

2. To move through it, use the mouse, the arrow keys or the space bar. In a wide window, the headings of a long page stand on its right. Select one to go there.
3. Select a link to follow it. Files open in Chevron, and pages from the web open in your browser. To come back, press Alt+Left (Ctrl+Minus on a Mac).
4. To tick off something in a list of things to do, select the box in front of it. Then press Ctrl+S (Cmd+S) to save that.
5. To copy a piece of code, move the pointer onto it and select **Copy**.

To make the text larger, press Ctrl+= (Cmd+=).

### Change a page

1. Select **Write** at the top of the page, or press Ctrl+Shift+E (Shift+Cmd+E on a Mac). You see the text with all its signs.
2. Type. This table has the signs that you need most:

   | To get this | Write this |
   |---|---|
   | A large heading, a smaller one | `# Results`, `## First week` |
   | A bold word, a slanted word | `**important**`, `*maybe*` |
   | A point in a list, a numbered one | `- apples`, `1. Open the file` |
   | Something to do | `- [ ] Ask the clinic` |
   | A link to a file or a page | `[the plan](plan.md)` |
   | A picture | `![Visits for each week](plot.png)` |

3. Select **Read**, or press the same keys again, to see the finished page.
4. Press Ctrl+S (Cmd+S) to save.

To see both at once, press Ctrl+\ (Cmd+\\). You write on the left, and the finished page on the right goes along.

![The text of a page on the left, and the same page finished on the right](images/write-and-read.png)

If you would rather see the text first every time, use the command **Open Markdown as a Finished Page: On or Off**.

### What a finished page can't show

- Pictures from the web. You see a link instead, because opening a page should not tell a stranger that you read it. Put the picture into the project to see it.
- Drawings. Files that end with `.svg` have to be opened in a browser. Diagrams that are written as code, such as Mermaid, stay code.
- Large formulas. Simple ones look as they should. A matrix, for example, stays as somebody wrote it.

## How to search and replace

### Search in the file on the page

1. Press Ctrl+F (Cmd+F on a Mac). A field opens at the top right.
2. Type what you are looking for. All places are marked, and the field says how many there are.
3. Press F3 to go to the next one.

### Replace it with something else

1. Press Ctrl+H (Option+Cmd+F on a Mac). A second field opens below the first.

   ![A script with all places marked where the word visits is, and the fields for searching and replacing at the top right](images/replace.png)

2. Type the new text into it.
3. Select **Replace** for one place, or **Replace All** for the whole file.

### Search in all files of the project

1. Press Ctrl+Shift+F (Shift+Cmd+F) and type the word.
2. Select a line to open the file there.

To replace in all files, press Ctrl+Shift+H (Shift+Cmd+H) instead. You see every place first, and can leave files out. **Undo** brings all files back, as long as nobody has changed them since.

To search in your other projects as well, see [How to find something in all projects](#how-to-find-something-in-all-projects).

## How to run code

You can run one line, or the whole file. The results stay below the page, and so do your variables.

1. In the list of files, select a script.
2. Put the cursor into a line and press Ctrl+Enter (Cmd+Enter on a Mac).
3. The first time in a folder, Chevron asks before it starts a program, and shows which one. Select **Start R** or **Start Python**.

   ![The question Start R?, with the path of the program and the buttons Choose Another, Cancel and Start R](images/start-r.png)

4. Look at the result below the page. The cursor is at the next line of code already, so you can press the same keys again.

   ![An R script with three selected lines, and the plot they drew below it](images/results.png)

5. To run the whole file, select **Run File** at the top, the small triangle.

More that helps:

- To run a few lines, mark them with the mouse first. Then press the same keys.
- To try something quickly, type code into the line at the bottom of the results and press Enter.
- To see a plot larger, select it. **Copy Image** copies it for a slide or an email.
- To stop code that takes too long, press Ctrl+. (Cmd+. on a Mac), or select **Stop** at the top. Python keeps your variables. R loses them.
- To start afresh, select **Restart** above the results. All variables are gone then, and your files stay as they are.

Your code runs as it is on the page, saved or not.

## How to look at a table

1. Look at the list beside the results. Tables come first.
2. Select the name of a table. For a table in a file, select the `.csv` file in the list of files instead.
3. To sort the table, select the name of a column. Select it again for the opposite order.
4. To see only some rows, type a word into **Rows that contain…**.

   ![A table sorted by waiting time that shows only the rows with the word harbour](images/table.png)

5. To learn more about a column, rest the pointer on its name.

Looking at a table never changes it. Tables with millions of rows work too.

## How to look at a map

Chevron shows files that end with `.geojson`, `.gpkg` or `.shp`, and tables in R that say where their rows are. It reads them with R and the R package `sf`. Python can't show maps in Chevron yet.

### Open a map

1. Select the file in the list of files. For a table in R, select its name beside the results, then **Map** at the top.
2. If R isn't running, select **Start R**.
3. To put something else on the same map, select **Add Layer…** and choose it.
4. Drag the map to move it, and scroll to get closer. **Fit** shows everything again.

   ![A map of an island with districts in five shades of blue and clinics as orange dots. One district is chosen, and its row is beside the map.](images/map.png)

5. To give each place a colour, select **Shade by a column…** below the name of the layer and choose a column. The list below says what the colours mean.
6. Select a place to see its row. For a table in R, **Show in Table** takes you there.
7. To hide a layer, turn off the switch beside its name.

### Find out what is wrong with a map

Maps go wrong quietly: R calculates with them and says nothing. So Chevron looks for the usual mistakes by itself. What it finds is below each layer, and below **The layers together** when it is about two of them.

![The same map with a third layer. Below it, Chevron says that latitude and longitude are swapped, and shows the code that helps.](images/map-wrong.png)

| What you see | What it means |
|---|---|
| “Latitude and longitude are swapped” | The two numbers of each place are in the wrong order. The places are somewhere else, or nowhere. |
| “Nothing says which coordinate system its numbers are in” | R can't tell where on Earth this is. Ask whoever made the file. |
| “Its numbers look like longitude and latitude, but it says that they are meters” | Every distance will be wrong. |
| “Areas measured in this coordinate system come out” too large or too small | The map is fine to look at, but not to measure in. |
| “One shape has a border that crosses or touches itself” | Its area can come out as nothing. |
| There are more rows than “different shapes” | A shape was matched several times. If you add up a column, some places count more than once. |
| Two layers “have no place in common” | If they are far apart, one of them is probably in the wrong place. Neighbours are fine. |

1. Read the sentence. **Wrong** comes first, then **Worth a look** and **Good to know**.
2. If there is code below it, select **Copy Code** and paste it into your script.
3. Run your script again. The map changes by itself.

Chevron never changes a map. It doesn't find every mistake, so “Nothing looks wrong” is not a promise.

### What a map can't do here

- It has no streets or place names behind it, because Chevron would have to tell a server on the internet where you are looking.
- It can't look up addresses, draw new borders, or show pictures from satellites.
- It isn't made for printing. For a report, draw the map in R.

## How to find a mistake step by step

Use this when code runs but does something you don't expect. It lets you stop in the middle and look at the values.

1. Click beside the number of a line. A red dot shows that the code will pause there.
2. Press F5. The code runs until it reaches that line.
3. Look at the variables on the right. To try something, type code into the field at the bottom. It sees the same variables.

   ![Code that is paused at line 6, with the values of its variables below](images/paused.png)

4. To go one line further, select **Step Over**, or press F10.
5. To run on, select **Continue**, or press F5.
6. To remove the red dot, click it again.

Code that stops with an error pauses there too, so that you can see what the values were.

## How to get help while you write code

Chevron can offer names while you type, mark mistakes and explain functions. This is called code help. You set it up once for each language, and it needs the internet for that.

1. Open a file with R or Python code.
2. At the bottom, select **Set Up Code Help…**.
3. Read what will be installed, and select **Install**. This can take some minutes. It goes into a folder of its own, so your packages stay as they are.

From then on:

- While you type, a list offers names. Press Enter to take the one that is marked.
- A wave under a word marks a mistake or a warning. The line at the bottom says how many there are, and a click on it lists them.
- To read about a function, put the cursor into its name and press F1.

  ![A small window at a word with a wave under it: it is not defined, and below that is what the function does](images/code-help.png)

- To see where a function is written, press F12.
- To rename something everywhere, press F2.
- To tidy up the file, press Ctrl+Shift+T (Shift+Cmd+T on a Mac).

Your code stays on this computer.

## How to work with reports and notebooks

Reports are files that end with `.qmd` or `.Rmd`, and notebooks end with `.ipynb`. They have text and code on one page. Each piece of code stands in a grey box, which is called a chunk.

1. In the list of files, select the report or the notebook.
2. To run a chunk, select the small triangle at its top right.

   ![A report with a heading, text and two grey boxes with code, each with a small triangle](images/report.png)

3. Look at the result below the page.
4. To run all chunks, select **Run File** at the top.

To read the report without its signs, select **Read** at the top of the page. Select **Write** to go on with it.

Results appear below the page, and not under each chunk. Chevron doesn't make the finished document out of a report. To let others read it, [publish it](#how-to-publish-an-app-or-a-report).

## How to use a terminal

In a terminal, you type commands instead of selecting buttons. You need it for some programs, such as coding agents that have no window.

1. Below the page, select **Terminal**. If you don't see it, press Ctrl+Shift+\` on any computer. The key with the \` is at the top left of many keyboards.
2. Type a command and press Enter. The terminal is in your project's folder already.

   ![A terminal below a script, which says that all 20 tests passed](images/terminal.png)

3. To open another one, select **New Terminal** and choose a program from the list.
4. To close it, select **Close Terminal**. If something is still running in it, Chevron asks first.

To copy from a terminal, mark the text and press Ctrl+C (Cmd+C on a Mac). To stop the program that is running, press Ctrl+C with nothing marked. This is Ctrl+C on a Mac too.

Only run commands that you understand or that come from somebody you trust. What you do in a terminal goes past Chevron, so it can't protect you there.

## How to write a program in Rust

1. Select **New Project…** and the kind **Rust Program**. Type a name, and select **Create Project**. It starts with a small example that works.
2. On the left, select **App**, or press Ctrl+Shift+A (Shift+Cmd+A on a Mac).

   ![The page App with the parts Code and Program, and the sentence: All 2 tests pass](images/rust.png)

3. If the page offers **Get Rust**, select it, and follow the page that opens in your browser. Then come back to Chevron.
4. Select **Check**. Wait for the sentence that says whether the tests pass. If one fails, select the line beside it to go there.
5. Select **Run**. The terminal below shows what the program prints.
6. To give the program to somebody else, select **Build for Others**. The page then says where it is.

If you have a project in Rust already, open its folder. The page **App** is there as well. Save your files before you run them, because Rust builds what is on the disk.

To see names while you type, and mistakes in the code:

1. Open a file that ends in `.rs`, and select **Set Up Code Help…** below the page.
2. Read what the window says. If you trust the project, select **Start**.
3. Wait until **Reading the project…** below the page is gone. For a small project, that takes less than ten seconds.
4. Save the file to have the compiler look at it. A wavy line shows each mistake. Point at it to read what is wrong.

From then on, Chevron builds the project in the background, and that runs its build scripts and macros. If an agent changes one of them, such as the file `build.rs`, the new version can run as soon as you accept it. The page with the changes warns you before that.

You can't run single lines of Rust, or go through the code step by step.

## How to turn research into an app

Use this when a calculation in R should become a page or a program for other people. The calculation exists twice then, and Chevron checks that both find the same. R decides what is right.

1. Select **New Project…** and the kind **Scientific App**. Type a name, and select **Create Project**.
2. On the left, select **App**. The page shows four parts from top to bottom. The blue button is always the next step.

   ![The page App, with Research, Core, App and Shared Data below each other](images/app.png)

3. If the page offers **Get Rust**, select it, and follow the page that opens in your browser. Then come back to Chevron.
4. Select **Check**. The first time takes some minutes, because everything is built. Wait for the sentence “It finds the same as R”.
5. Select **Open in Browser**. If the page offers **Get It** first, select that. It adds what Rust needs to build for browsers.
6. To give the app to somebody else, select **Build for Others**. Then hand over the folder `desktop` together with `shared` and the data.

The example has made-up numbers. To put your own method in its place:

1. Change `research/estimate.R`, and run it with the button beside **Research**.
2. Change `core/src/lib.rs`, or let an agent do it.
3. Select **Check** until it says again that both find the same. If the numbers differ, the page shows both.

**Deploy** can't publish such an app, because Posit Connect doesn't run programs like this one. The server of the app has no sign-in. Ask the people who look after your servers before others can reach it.

## How to ask an agent and let it change your code

An agent reads your code, answers questions and writes changes. You talk to it in the column on the right. It can't save anything by itself.

### Switch an agent on

You do this once.

1. Press Ctrl+L (Cmd+L on a Mac). If no agent is switched on yet, the window **Connect Agents** opens.

   ![The window Connect Agents. Under In this window, the switch beside Claude Code is on](images/connect-agents.png)

2. Under **In this window**, turn on the switch beside Claude Code or GitHub Copilot. If it says **Not found here**, the program isn't installed on this computer. Chevron Agent is a part of Chevron, but [it needs a model first](#how-to-use-chevron-agent-with-a-model-of-your-own).
3. Select **Done**. A field to write in is at the bottom of the column now.

The buttons **Connect** further down are for something else: agents that [you start somewhere else](#how-to-use-an-agent-that-you-start-somewhere-else). They don't give you a field to write in.

Claude Code and GitHub Copilot work with your own account. If the agent isn't signed in, Chevron shows a command after your first question. Copy it into a [terminal](#how-to-use-a-terminal), press Enter, and sign in on the page that opens. Then ask again.

### Ask a question or ask for a change

1. Open the file that your question is about. The agent learns which file is open and which lines you marked.
2. Write into the field at the bottom of the column, and press Enter.

   ![The agents' column, with a question and what the agent has done so far](images/agent-works.png)

3. Watch what it does. Grey lines say what it reads, and its words appear below them.
4. If it asks something, answer in the same field.

Good questions say what you want and how you will know that it is right:

- “What does this script do? Explain it to somebody who doesn't write code.”
- “The average in line 6 looks too high. Find out why, and propose a fix.”
- “Add a plot of the visits for each week. The axis should start at zero.”
- “How do I publish this in Chevron?”

For something new, select the + at the top of the column first. This starts a new conversation.

### Review a change

What an agent writes is only a proposal until you accept it.

1. When the agent proposes changes, press Ctrl+R (Cmd+R on a Mac). The page shows each file: what goes is red, and what comes is green.
2. Read the first line. It says whether the change was tested and what came out.
3. If it is not tested yet, look at the line below that. On a Mac, it says that the tests get no network and none of your other files. On Windows and Linux they can use both, so read what the agent wrote first.
4. Select **Run Tests**.

   ![Two changed files, and above them the sentence: All 42 tests pass with this change](images/review.png)

5. Select **Accept** or **Reject** for each file, or **Accept All** at the top. Accepted changes are saved at once.

If tests fail, the page names them. It also says which ones failed before the change. You can send the failures back to the agent with the button below them.

![A change with the red sentence: 1 of 42 tests fails because of this change, and 1 failed before](images/tests-fail.png)

On a Mac, tests that need a database, a website or another file of yours fail, because they are kept in. If that is the reason, and you trust what the agent wrote:

1. Select **Give Them Access**. The tests run again, now with the network and all your files. That counts for this project from now on.
2. To take it back, select **Keep Them In** on the same page.

If the page says that a file has hidden characters in it, look for the red marks in the changes. Such characters don't show in most programs, and can make code look different from what it does. Select **Reject** if you don't know why they are there.

If the page says **Some of this can run by itself once you accept it.**, the change belongs to a Rust project with code help. The lines below name the files. Read them closely, or ask somebody who knows Rust, because they can use the network and all your files. If you don't know what they do, select **Reject**.

### The ring and its cloud

The ring above the field shows how the agent is doing.

| What you see | What it means |
|---|---|
| A grey cloud that stands still | It has nothing to do. |
| A blue cloud that turns slowly | It is thinking, or reading something. |
| Lights that flicker in the cloud | It is writing. |
| An amber mark on the ring | It waits for you: a question, or a change to review. |

To stop it, select **Stop** beside the ring.

## How to use Chevron Agent with a model of your own

Chevron Agent is an agent that belongs to Chevron. You don't install anything for it. You choose the model that it thinks with, and what the agent reads goes to that model and nowhere else.

### Connect a model

| Where the model is | What you need |
|---|---|
| Microsoft Foundry | The name of the resource, a key, and the name of a deployment with a Claude model |
| Amazon Bedrock | The region, an API key for Bedrock, and the name of a Claude model |
| Ollama, on this computer | Ollama has to be running, with a model that can use tools. No key. |

1. Open the list of commands and select **Connect a Model…**.
2. Select the place where your model is.
3. Fill in the fields. Paste the key yourself, and never give it to an agent.

   ![The window Connect a Model in Microsoft Foundry, with a resource, a hidden key and the name of a deployment](images/connect-model.png)

4. Select **Connect**. Chevron asks the model one very short question. With a model in the cloud, this costs a tiny amount.

If the model answers, Chevron Agent is switched on and uses it. If not, a red sentence says what is wrong.

A model on your own computer costs nothing, and what you ask stays with you. It is also slower, and makes more mistakes than a large one. If the name of a model in Ollama ends with “cloud”, it doesn't run on your computer: Ollama sends your questions to its own servers.

### Work with it

You [ask it and review its changes](#how-to-ask-an-agent-and-let-it-change-your-code) like any other agent. Three things are different:

- For longer work, it shows a list of its steps. A tick means that a step is done, and a dot means that it works on it.
- When it is done, a grey line says how many tokens it used. Tokens are pieces of words, and you pay for them. Models in Ollama have no such line.
- After 60 steps for one question it stops and tells you what is left. Ask it to go on if it should.

![Chevron Agent at work, with its list of three steps: one is done, one goes on, and one is still to do](images/own-agent.png)

### See a plan before it changes anything

1. Select **Plan First** below the field where you write. The words turn blue.
2. Write what you want, and press Enter. The agent looks around and says what it would do. It can't propose changes now.
3. If you like the plan, select **Plan First** again to turn it off. Then write “Go ahead”, or say what should be different.

### Change the model

You can connect several models, for example a large one for hard questions and a small one for quick ones.

1. Select the name of the model below the field where you write. It is only there if you have more than one.
2. Select another model. The conversation goes on, and the new model learns what was said before.

To remove a model, open **Connect a Model…** and select the cross beside it. If no other model needs its key, Chevron forgets the key too.

## How to use models from Microsoft Foundry

Use this if your organization has models in Microsoft Foundry, and Claude Code or GitHub Copilot should work with those instead of with your own account. For Chevron Agent, [connect a model](#how-to-use-chevron-agent-with-a-model-of-your-own) instead. What you tell the agent then goes to that resource.

You need three things from the people who look after Foundry: the name of the resource, a key, and the name of a deployment. A deployment is a model that somebody has set up in the resource.

1. Open the list of commands and select **Connect Microsoft Foundry…**.
2. Under **Resource**, type the name, or paste the address from the portal.
3. Paste the key under **Key**.
4. For Claude Code, type the name of a deployment with a Claude model. A second one, for quick steps, is optional.
5. For GitHub Copilot, type the name of a deployment, such as one with a GPT model. If the name doesn't say which model it is, add that in the field below.

   ![The window Connect Microsoft Foundry, with a resource, a hidden key, and two deployments for Claude Code](images/foundry.png)

6. Select **Connect**. Chevron asks the resource whether the key is right. It doesn't use a model for that.
7. If the window **Connect Agents** opens, turn on the switch beside the agent.

Leave the fields of an agent empty if it should keep your own account. In a conversation, a grey line says which deployment the agent uses.

Claude Code can also work without a key. It then uses the Microsoft account that is signed in to the Azure CLI, a program from Microsoft. Sign in there with `az login` first. GitHub Copilot always needs a key.

To stop using Foundry, open **Connect Microsoft Foundry…** again and select **Disconnect**. Agents that you start somewhere else don't use this. They have settings of their own.

## How to use an agent that you start somewhere else

Use this if you work with an agent in a terminal or in another editor, such as Claude Code, Codex, GitHub Copilot or Copilot in VS Code. You go on talking to it there. Its changes arrive in Chevron, where you review them.

1. Open the list of commands and select **Connect Agents…**.
2. Under **Started elsewhere**, select **Connect** beside the agent. The line below it shows the command that this runs.
3. Select **Done**.
4. Start the agent in the folder of your project, for example in a terminal of Chevron.
5. Tell it to use Chevron: “Use Chevron to propose the change.”
6. When its changes arrive, press Ctrl+R (Cmd+R on a Mac) and [review them](#review-a-change).

Such an agent also has tools of its own. With those, it can read files and run commands without Chevron. To start Claude Code with nothing but Chevron's tools, use this command:

```
claude --tools=
```

There is a third kind: an agent that runs on a server and takes tasks from your board. Somebody in your organization has to run it. To add one, select **Integrations** on the left, and then **Add…** beside **Agent on a Server**.

## How to see code, a terminal and agents side by side

1. At the top right of the page, select the button with three panes. Its name is **Split Screen**.
2. Now code is at the top, a terminal is below it, and agents are on the right. Each of the three has tabs.

   ![Code above a terminal in the middle, and on the right two conversations with agents as tabs, with a cloud in a ring](images/split.png)

3. To start another conversation, select the + above the agents. To go back to an earlier one, select its tab.
4. To make one of the three larger, drag the edge between them.
5. To go from one to the next without the mouse, press F6.

To go back to a single page, select **Split Screen** again. Your terminals and agents go on.

## How to check what agents did and what left this computer

### See every change that was proposed

1. Open the list of commands and select **Show or Hide History**.
2. Select a line to see the change again. This also works for changes that you rejected.

   ![The history, with changes from several days, who made them, what the tests said and what was decided](images/history.png)

3. For your other projects, select **All Projects** at the top right.

### See what was sent from this computer

1. Open the list of commands and select **What Left This Computer…**.
2. Read who got something, and what it was called. Red lines say what was held back, and why.

   ![The list of what left this computer, with a data file that was not given to an agent](images/what-left.png)

3. To look at the files with these lists, select **Show the Files**.

Files that you download from a server are in the list, too. It covers what goes through Chevron. It can't see what a program in a terminal sends.

### Keep a record of everything

If somebody may ask you later who did what and when, turn on the audit log. It is off until you do that.

1. Open the list of commands and select **Show or Hide Audit Log**.
2. Read what is written down and what isn't. Then select **Turn On Audit Log**. From now on, you see **Audit log on** at the bottom of the window. Select it to open the page again.
3. To find something, type a word at the top, such as the name of a file. You can also select **Everything** to see only one kind of entry, or **Any Time** to choose the days.

   ![The audit log with a morning's work: code, an agent, files, a commit and something that was refused](images/audit-log.png)

4. Select an entry to see everything about it.
5. To give the list to somebody, select **Export…**. You get a table that Excel can open, with all entries that fit what you searched for.

To prove that nobody has changed the log:

1. Select **Check for Changes**. Chevron goes through all entries and says what it found.
2. Select **Copy Number and Seal**, and send that to a colleague or keep it somewhere else. If a later check finds nothing and that entry still has the same seal, nobody has changed anything up to there.

   ![The result of the check: nothing was changed, with the number and the seal of the last entry](images/audit-checked.png)

The log also has your uploads and downloads, and what agents do in a project on a server. It doesn't have what you type in a terminal, what your code prints (also in errors), what other people do on a server, or passwords and keys. The code that you run and the questions that you ask are in it, so don't put names of real people into them. The log stays on this computer.

To stop, select **Turn Off**. The entries stay, and the log says when you turned it off. If you see **Your organisation keeps it on** instead, you can't turn it off.

## What agents can and can't do

This is true for agents in the window, and for others as long as they use only Chevron's tools.

| An agent can | An agent can't |
|---|---|
| Read the code and the texts of the project | Open data files, tables or results |
| Search your other projects and notes, unless you switched them off | See passwords, keys, or numbers that point at a person. They are taken out first. |
| Propose changes to files, new files and notes | Save anything. You accept or reject every change. |
| Propose a plan, and take tasks from the board | Say that a task is done. Only you can. |
| See which tests passed or failed with its change | Run your code, or use the buttons in this window. Only you start the tests, unless you selected **Always Run**. |
| See the coordinate systems and columns of your open maps, and what Chevron found wrong | See where anything on a map is, or a value from it |
| Look things up in this guide | Publish something, or push to GitHub |

Chevron takes out what looks like a password or a personal number. It can't recognise people's names in a text. So keep real people out of code, notes and questions.

### If you are an agent and somebody asks you about Chevron

- Answer from this guide, in numbered steps, with the names on the screen as they are here.
- Give the keys for the computer that the person uses. Those for a Mac are in brackets, or in the last column of a table.
- Say what the person has to do. You can't press buttons, open pages or change settings for them.
- If the guide doesn't say it, tell the person so, and don't guess. The [README](../README.md) has more details about each part, and its limits.

## How to work on several projects at once

You don't need a window for each project. They can all be open in this one, and they go on working while you look at another.

1. Above the list of files, select the name of your project. Then select another project, or **Open Folder…**.
2. Look at the top of the window. Each project has a tab there now.

   ![Four open projects as tabs with coloured dots, and the agents of all of them on the right](images/projects.png)

3. To go to a project, select its tab, or press Ctrl (Cmd on a Mac) and the number of its place, such as Ctrl+2.
4. Watch the dots on the tabs:

   | Dot | What it means |
   |---|---|
   | Amber | The project needs you, for example to review a change. |
   | Red | Something is working there. |
   | Grey | Something was finished while you were elsewhere. |

5. To see who works on what, look at the agents' column. It lists the agents of all your projects. Select one to go to its project.

To close a project, point at its tab and select the cross. If something isn't saved or still running, Chevron asks first. When you start Chevron the next time, your tabs are there again.

## How to turn a problem into a plan

Use this when somebody needs something new and nobody has written down yet what it has to do. It takes three roles: one person asks, another one decides, and somebody builds it.

This needs R, and a folder with the questions and rules of your organization. That folder isn't part of Chevron. If you don't have it, ask the people who gave you Chevron.

### Choose the folder, the first time only

1. On the left, select **Requests**.
2. Select **Choose Folder…**, and choose the folder with the rules.
3. Select **Use This Folder**. The list of requests opens.

### Ask for something

1. Select **New Request**. The first page asks what the problem is.
2. Answer in your own words, and type your name.

   ![The question What is the problem?, with an answer in somebody's own words](images/ask-request.png)

3. Select **Continue** after each question. The last page shows all your answers.
4. Select **Submit Request**. The requirements are drafted now. This can take some minutes, and you can go on with something else.

To stop in the middle, select **Finish Later**. Your answers stay on this computer.

### Decide what has to be true

Somebody else has to do this, and not the person who asked.

1. In the list, select the request. It shows what was drafted.
2. Select **Confirm** or **Reject** for each requirement. To change its words first, select **Reword or Add a Note**.

   ![A request with three requirements, and buttons to confirm or reject each one](images/request.png)

3. Look at **Done when**. It says how somebody can tell that the requirement is met. You can add an example, as shown below.
4. Type your name into the field below the requirements.
5. Select **Approve Request**. A plan with steps appears after a while.

If a requirement quotes somebody, reword it before you approve it, because agents see it later.

### Add an example

The finished app has to get every example right.

1. Below the requirement, select **Change the Checks**.
2. Select **Add an Example**.
3. Type what is worked out, such as *Visits in a week*.
4. Type the values that it starts from, one on each line, such as *Monday = 12*. Make them up, and don't use anything about real people.
5. Type the right answer.
6. Keep at least one example from agents: select **Agents may see this example** to remove the tick. Otherwise an agent could write the answers into the app instead of working them out.
7. Select **Save Decisions**. If something is not clear, the page says so next to the example, and nothing is saved yet.
8. Read the example again under **Done when**. If it says what you meant, go on with the approval.

   ![An example for the visits in a week, with two values, the right answer and an empty box beside: Agents may see this example](images/example.png)

Some things can't be worked out, such as whether a page is easy to read. For those, select **Add a Question** and choose who answers it.

If the request changes something that was approved before, look at **Earlier Requests** and choose that request. Then tick each check that no longer counts. All others still count.

### Begin the work

1. Open the project that the request is for.
2. On the left, select **Requests**, and then the request.
3. Select the blue button with the name of your project. The board opens with the new tasks.

What was approved is in the project now too, in the folder `delivery`. Leave that file as it is, so that the app can be checked against it before a release. **Before a Release**, on the page of the request, says whether it is still the approved one, and can put it back.

To change something that is approved, select **Ask for a Change**.

## How to plan the work on a board

Every project has a board. It shows what has to be done, who does it and how far it is.

1. On the left, select **Board**.
2. Type a task into **Add a task…** and press Enter.
3. Drag the task to another column when its state changes.

   ![A board with four columns, from To Do to Done, and two milestones above them](images/board.png)

4. To say more about a task, select it. Under **Done when**, write how somebody can tell that it is finished.

   ![A task with its description, three points that say when it is done, and what happened so far](images/task.png)

5. Select **Save**.

Larger pieces of work have names of their own. A *milestone* is a result that people can use, often with a date. An *epic* is a part of the work that takes several tasks. The buttons for both are at the top right of the board.

### Let an agent do a task

Ask for it by its key: “Take the task FR-9.” The key is on the card. Agents put finished work into the column for review, and only you can move it to the last one.

## How to let an agent plan the work

You say what you want, and an agent proposes the milestones, epics and tasks. You only accept.

1. On the left, select **Board**.
2. If the board is empty, type what should be ready first. Then select the blue button that begins with “Plan with”.
3. If Chevron asks who should plan this, select one of the agents.
4. Wait for the plan. The board shows what the agent is doing.
5. Remove the tick from everything that you don't want.

   ![A plan from an agent on top of the board, with a tick beside each milestone, epic and task](images/plan.png)

6. Select the blue button to put the rest on the board, or **Reject Plan**.

Nothing is added before the last step. To get a different plan, select **Ask for Changes…** and say what should be different.

If the board has tasks already, select **Plan…** at the top. To plan only one milestone or epic, select it first.

A new project is planned as soon as you create it, if an agent works in Chevron already. To plan it yourself, turn the switch off in the window **New Project**.

## How to see the plans of all projects

1. On the left, select **All Projects**. Each line is one project, with its progress and its next date.

   ![The page All Projects, with the progress of each project, its next date and what waits for you](images/all-projects.png)

2. Select a line to open the board of that project.
3. To see the tasks of all projects together, select **Board** at the top of this page. **Only Mine** leaves the tasks with your name.

Your plans may already be in Azure DevOps, TeamDynamix or Wrike. To bring them in, select **Add Projects…**, choose the service and sign in. Changes go back only when you send them: open the list of commands and select **Send Changes to Services…**. You choose there what goes.

## How to find something in all projects

There are two ways. Memory Alpha is best for a question, such as how you handled something before. The search is best for an exact word or name.

### Ask Memory Alpha

1. On the left, select **Memory Alpha**. The first time, select **Turn On**.
2. Type what you are looking for into **Search all projects and notes**.
3. Select a result to open it.

Without a search, the page shows which of your projects belong together.

![Projects in four groups, with lines between those that have something in common](images/memory-alpha.png)

Agents can use Memory Alpha too, but never your data files. The page has a switch for each project and for your notes. Turn it off for what agents should not see.

### Find an exact word

1. Press Ctrl+Shift+F (Shift+Cmd+F on a Mac) and type the word.
2. At the top right, select **All Projects**.
3. Select a line to open its file there.

   ![Places with the same word in the files of several projects](images/search.png)

### Write something down for later

Press Ctrl+Shift+N (Shift+Cmd+N on a Mac) and type a name. Your note is a part of every later search.

## How to keep keys and passwords out of your code

A script often needs a key or a password, for example for a database. Never type it into the script, because everybody who gets the script gets the key too. Keep it here instead.

1. On the left, select **Integrations**.
2. Select **Add Integration…**, then the kind of key, such as **API Key or Token**.
3. Type a name for it, and the key.

   ![The window for a key. It is shown as dots, and below it is the line of code that reads it](images/add-key.png)

4. Under **Scripts get this in**, choose the projects that may use it.
5. Copy the line for R or Python into your script. It reads the key when the script runs.
6. Select **Save**.

The page then lists all your keys. The switch beside each one turns it on or off for the open project.

![A list of integrations, each with the names of its variables and a switch](images/integrations.png)

Agents see neither the key nor its name. Windows and a Mac keep the keys safely. On Linux, Chevron forgets them when you close it, and you type them again the next time.

When you start Chevron after an update, a Mac may ask whether Chevron may use a key from your keychain. Type the password of your Mac, and select “Always Allow”.

## How to keep a history and use GitHub

Git remembers every version of your project that you commit. You can keep this history to yourself, or share it on GitHub.

### Start a history

1. On the left, select **Git**.
2. Select **Start a History**.

### Commit: keep the present version

1. On the page **Git**, look at the list of files that have changed. To see what is different in one, select it.
2. Put a tick beside the files that belong together.
3. Say in the field above them what changed, and why.

   ![The page Git with six changed files, three of them with a tick, and the last commits below](images/git.png)

4. Select the blue button below the field. It says how many files it commits.

Chevron leaves out what should not go: files with passwords never get a tick, and files that may hold data wait for your decision.

### Put the project on GitHub for the first time

1. Commit your files first.
2. Select **Publish to GitHub…**.
3. Select **New Repository in Browser…**, and create an empty repository on the page that opens. Leave out the README there.
4. Copy the address of the new page, and paste it into the field.

   ![The window Publish to GitHub, with a button for a new repository and a field for its address](images/publish.png)

5. Select **Publish**.

### Work with others on GitHub

1. Select **Pull** to get what the others have changed.
2. Select **Push** to send your commits. Chevron looks through them first, and asks if something in them may be private.

### When the main version is protected

A push to it is refused then. Your changes need a pull request first, in which somebody can look at them before they count.

1. Select **Branch**, and then **New Branch…**. Type a name, such as `weekly-plot`, and select **Create Branch**.
2. Commit your files, and select **Push**.
3. Below the title of the page, select **Open Pull Request**. The browser shows GitHub's form for it.

### Start from a project that is on GitHub already

1. Select **New Project…**, and then **From GitHub**.
2. Paste the address of its page.
3. Select **Create Project**. You get all files with their history.

## How to connect GitHub with a key

Do this once for each server, such as github.com or the GitHub Enterprise of your organization. Then you can copy, push and pull without signing in. Your computer shows an SSH key instead. A key has two halves: the private one stays on this computer, and GitHub gets the public one.

1. At the top right, select **More**, and then **Connect GitHub…**.
2. Type the server the way it stands in your browser, such as `github.example.org`.

   ![The window Connect GitHub, with the name of a server and two keys of this computer](images/github.png)

3. If the window says that there is no key yet, select **Make a Key…** and choose a passphrase. It may stay empty.
4. Select **Copy** beside a key, and then **Open the Page for Keys**. Your browser opens.
5. On that page, select “New SSH key”, type a title such as the name of your computer, paste the key and save it. If you see “Configure SSO” beside the new key, select it and authorize your organization.
6. Go back to Chevron and select **Connect**. The window shows the account that answers.

Now **Push** and **Pull** on the page **Git** use the key, also for projects that you have already. To go back to the usual sign-in, open **Connect GitHub…** again and select **Disconnect**.

## How to share a project with your team

Use this if your team has a shared drive. Everybody opens the same project, and Chevron shows who else is there. It doesn't need GitHub.

### Choose the shared folder, the first time only

1. Open the list of commands and select **Team Folder…**.
2. Type the name that the others should see.
3. Select **Choose Folder…**, and choose a folder that everybody in your team can open.

### Share a project

1. Select the project's name above the files, and then **Share Project with Team…**.
2. Read the list of what stays with you. Data and results stay, unless you turn off **Leave out data and results**.
3. Select **Share**. A copy goes to the team and opens. From now on, work in the copy. Your own project stays as it is.

The others find it in their list of projects. While somebody else is in it, you see their name above the files and beside the file that they have open.

![A shared project in which Maria and Sam are working, with their names beside two files](images/team.png)

If you both change different lines of a file, Chevron puts them together. If you both change the same lines, it asks. **Keep Both** loses nothing: it saves your version beside theirs.

![The question You both changed the same lines, with the buttons Use Theirs, Use Mine, Cancel and Keep Both](images/same-lines.png)

Everybody who can open the shared folder can read the projects in it.

## How to work in a folder on a server

Use this if your data is on a Linux server that you reach over SSH. Your code runs there, and you see the results here. If you don't know whether you have such a server, you don't need this.

1. Select the project's name above the files, and then **Open Folder on a Server…**.
2. Type the name of the server and the folder. If your user name is a different one there, put it in front, such as `ana@server01`. If you don't know the path of the folder, select **Browse…** instead of **Connect**, and choose it from a list.

   ![The window Open a Folder on a Server, with the server server01 and a folder](images/server.png)

3. Select **Connect**.
4. The first time, Chevron asks whether you trust this server. Compare the fingerprint with the one that you got from the people who run it, and select **Trust and Connect**.
5. If the server asks for a password, type it and select **Continue**. Chevron never saves it.

From here on, almost everything works as it does for a folder on this computer:

- Files, search, scripts and terminals. Your code runs on the server.
- Opening and saving. The windows for that begin in the project's folder on the server. From there you can go to any other folder, or to **This Computer**.
- The board and plans by agents. The tasks are files in the project, so everybody who opens it there sees them.
- Agents in this window. They read the project through Chevron and propose changes. You decide about each one, and only then is it saved on the server. If they should stay out of this project, open the list of commands and select **Let Agents Use This Project: On or Off**.
- The page **Git**. The Git on the server does the work. It has to be version 2.31 or newer. If you have [connected GitHub with a key](#how-to-connect-github-with-a-key), **Pull** and **Push** use the key of this computer, and the key doesn't go to the server.

What works only for folders on this computer: **Guide**, **Memory Alpha**, **Deploy**, sharing with your team, help while you write code, and tests of a change before you accept it.

The list of files shows only the project. To see the rest of the server, [look around there](#how-to-look-around-on-a-server).

## How to look around on a server

Use this to find a folder or a file anywhere on a server that you reach over SSH, and not only in the project that is open. That includes the drives that the server has on the network.

1. Select **Explorer** on the left, or press Ctrl+E (Cmd+E on a Mac).
2. In the list on the left, select the name of the server. If it isn't there, [open a folder on it](#how-to-work-in-a-folder-on-a-server) once.
3. If the server asks for a password, type it and select **Continue**.
4. Below the name of the server, select a place:
   - **Home** is the folder of your account.
   - **All Folders** is the whole server, from the top.
   - The names below that are its drives, also those on the network.
5. Double-click a folder to go into it.

   ![The Explorer in the folder shared on server01. On the left are the places of this computer, and below them those of the server: Home, All Folders and three drives](images/explorer-server.png)

If the window is too narrow for the list on the left, select the name of the computer above the files. It opens a menu with the same places.

What you can do there:

| To do this | Do that |
|---|---|
| Open a file | Double-click it. When you save, it is saved on the server. |
| Work in a folder | Select it, and then **Open as Project** at the bottom |
| Go to a folder whose path you know | Type the path at the top, such as `/shared/flu-watch`, and press Enter |
| Find a file by its name | Type a part of the name, and select **Search Folders Below Too** |
| Copy something to this computer | Right-click it and select **Download…** |
| Copy files to the server | Select the + at the top, and then **Upload Files…** |
| Give something another name | Right-click it and select **Rename** |
| Make a folder | Select the + at the top, and then **New Folder** |

Good to know:

- You see what your account on that server may see. Chevron can't show more than that.
- A drive on the network is there only if the server is connected to it. A drive that you know from this computer, such as `S:`, may have another name on the server, or none. Ask the people who look after the server.
- Chevron doesn't move, copy or delete files on a server. Use a terminal for that.
- Agents don't see any of this. They can read only the project that is open.

## How to upload and download files

Use this to copy files between this computer and a project on a server. [Open the folder on the server](#how-to-work-in-a-folder-on-a-server) first. For a folder that is not in the project, [look around on the server](#how-to-look-around-on-a-server), and upload or download there.

### Upload: from this computer to the server

1. In the list of files, right-click the folder that should get the files, and select **Upload Files…**. For the project's top folder, open the list of commands and select **Upload Files…** there.
2. Select one or more files or folders, and then **Choose**. Hold Shift or Ctrl (Cmd on a Mac) to select several.
3. Read what would go. Files that may hold data are at the top. Change the folder if you want to. A folder that doesn't exist yet is made for you.

   ![The window Upload to server01, with the folder data/raw, two files that may hold data, and one file that stays here](images/upload.png)

4. Select **Upload**.
5. If a file with the same name is there already, select **Keep Both** or **Replace**.

You can also drag files from another window onto Chevron. Then select **Upload**, or **Open Instead** if you only want to look at them.

### Download: from the server to this computer

1. In the list of files, right-click a file or a folder, and select **Download…**.
2. Choose where to put it, and select **Download**.
3. To see it, select **Show in Explorer**.

A download never replaces a file. If the name is taken, the new one gets a number, such as `visits 2.csv`.

### Good to know

- You can go on with your work. Select **Hide**, and look at the bottom of the window to see how far it is. **Stop** ends it.
- Files with passwords or keys, such as `.env`, stay where they are, in both directions. Chevron tells you which ones.
- Folders that programs make for themselves, such as `.git` or `node_modules`, are left out.
- Both directions are listed under **What Left This Computer**. Your organization can forbid one or both.

## How to stay connected to a server

Chevron can connect to a server by itself, when it starts and again after a break. The projects that you had open there come back in their places.

1. At the top right, select **More**, and then **Connect Servers…**.
2. Turn on the switch beside the server. If it isn't in the list, select **Add a Server…** first.

   ![Four servers with a switch each: one is connected, one can't be reached, and one needs you](images/servers.png)

3. Select **Done**.

What the words below the name of a server mean:

- “Can't be reached”: Chevron goes on trying by itself. Often a VPN is switched off.
- **Needs you**: the server didn't let you in. Select **Try Now** to enter your password again. Chevron doesn't try by itself, because some servers lock an account after a few wrong passwords.

With an SSH key, you don't have to type anything. With a password, Chevron asks once each time it starts.

## How to publish an app or a report

Others can then open it in their browser. For this, your organization needs a server with Posit Connect.

1. Open the project and select **Deploy** at the top. This button is only there if the project has an app or a report.
2. The first time, type the address of your server and your key. You make the key on the server, under your name.
3. Select **Continue**.
4. Check the list of files. Data goes only if you tick it, and files with passwords never go.

   ![The window before publishing, with every file that goes to the server](images/deploy.png)

5. Select **Deploy**. This can take some minutes.
6. When it is ready, select **Open in Browser** to look at it, or **Copy Link** to send it to somebody.

   ![The message that Flu Watch is on Posit Connect, with buttons to copy the link and to open it](images/deployed.png)

At first, only you can open the result. You decide on the server who else may. The next time, the same button replaces the old version.

## How to write a guide like this one

Every project can have a guide for the people who use the result.

1. On the left, select **Guide**.
2. If the project has no guide yet, select **Start the Guide**.
3. Select the request to your agent above the page, and send it. The agent proposes a text, and you review it like any other change.
4. Where a picture is missing, press Windows+Shift+S, or Ctrl+Shift+Cmd+4 on a Mac, and select the part of the screen that matters.
5. Select **Paste Picture**, and look at it once more. If it shows only made-up data, select **Add to Guide**.

   ![The window Add This Picture? with a plot, and a reminder to show no real names, numbers or results](images/add-picture.png)

6. To give the guide to people without Chevron, select **Save as Web Page…**. This makes one file with all pictures in it.

   ![A user guide with numbered steps and a picture](images/guide.png)

Chevron tells you when a picture is missing, and when the code is newer than the guide.

## How to change how Chevron looks and behaves

All of these are in the list of commands. Press Ctrl+Shift+P (Shift+Cmd+P on a Mac), type a part of the name, and press Enter.

| To do this | Use this command |
|---|---|
| Make the text larger or smaller | **Make Text Larger**, **Make Text Smaller** |
| Have a dark or a light window | **Use Dark Appearance**, **Use Light Appearance** |
| Follow the setting of your computer | **Match the System Appearance** |
| Stop everything from moving | **Turn Animations On or Off** |
| Not open the files of last time with a project | **Reopen Files with Their Project: On or Off** |
| See the text of a Markdown file first, and not the finished page | **Open Markdown as a Finished Page: On or Off** |
| Stop the names and marks while you type | **Code Help: On or Off** |
| Run your code with another version of R or Python | **Choose R or Python Version…** |
| Choose which agents may work | **Connect Agents…** |

## Commands and shortcuts

These are all commands of Chevron, by what they are for. You find each one in the list of commands: press Ctrl+Shift+P (Shift+Cmd+P on a Mac). A line means that there is no shortcut.

Some keys have names here: Period is the full stop, Equals is `=`, Minus is `-`, Backslash is `\`, and Backtick is `` ` ``.

### Find your way

| Command | Windows and Linux | Mac |
|---|---|---|
| Show All Commands | Ctrl+Shift+P | Shift+Cmd+P |
| Go to File… | Ctrl+P | Cmd+P |
| Go to Line… | Ctrl+G | Cmd+G |
| Show Next Tab | Ctrl+Tab | Ctrl+Tab |
| Show Previous Tab | Ctrl+Shift+Tab | Ctrl+Shift+Tab |
| Close Tab | Ctrl+W | Cmd+W |
| Read or Write This Page | Ctrl+Shift+E | Shift+Cmd+E |
| Show One or Two Pages | Ctrl+Backslash | Cmd+Backslash |
| Go to the Other Page | Ctrl+Shift+Backslash | Shift+Cmd+Backslash |
| Go Back to Where I Was | Alt+Left | Ctrl+Minus |
| Open Link at Cursor | Alt+Enter | Option+Enter |

### Projects and files

| Command | Windows and Linux | Mac |
|---|---|---|
| New Project… | – | – |
| New Project from GitHub… | – | – |
| Open Folder… | Ctrl+Shift+O | Shift+Cmd+O |
| Open Folder on a Server… | – | – |
| Upload Files… | – | – |
| Download… | – | – |
| Close Folder | Ctrl+Shift+W | Shift+Cmd+W |
| Show Next Project | Ctrl+Shift+PageDown | Shift+Cmd+PageDown |
| Show Previous Project | Ctrl+Shift+PageUp | Shift+Cmd+PageUp |
| New File | Ctrl+N | Cmd+N |
| Open File… | Ctrl+O | Cmd+O |
| Save | Ctrl+S | Cmd+S |
| Save As… | Ctrl+Shift+S | Shift+Cmd+S |
| Refresh Files | F5 | F5 |

### Pages

| Command | Windows and Linux | Mac |
|---|---|---|
| Show or Hide All Projects | Ctrl+Shift+K | Shift+Cmd+K |
| Show or Hide Requests | Ctrl+Shift+R | Shift+Cmd+R |
| Show or Hide Board | Ctrl+K | Cmd+K |
| Show or Hide App | Ctrl+Shift+A | Shift+Cmd+A |
| Show or Hide Guide | Ctrl+Shift+U | Shift+Cmd+U |
| Show or Hide Git | Ctrl+Shift+G | Shift+Cmd+G |
| Show or Hide Explorer | Ctrl+E | Cmd+E |
| Show or Hide Memory Alpha | Ctrl+Shift+B | Shift+Cmd+B |
| Show or Hide Integrations | Ctrl+Shift+I | Shift+Cmd+I |
| Show or Hide History | – | – |
| Show or Hide Audit Log | – | – |

### Search and replace

| Command | Windows and Linux | Mac |
|---|---|---|
| Find in File… | Ctrl+F | Cmd+F |
| Find Next | F3 | F3 |
| Find Previous | Shift+F3 | Shift+F3 |
| Replace in File… | Ctrl+H | Option+Cmd+F |
| Search in Project… | Ctrl+Shift+F | Shift+Cmd+F |
| Search in All Projects… | – | – |
| Replace in Project… | Ctrl+Shift+H | Shift+Cmd+H |

### Run code

| Command | Windows and Linux | Mac |
|---|---|---|
| Run Selection or Statement | Ctrl+Enter | Cmd+Enter |
| Run File | Ctrl+Shift+Enter | Shift+Cmd+Enter |
| Run Chunk | Ctrl+Alt+Enter | Option+Cmd+Enter |
| Stop Running Code | Ctrl+Period | Cmd+Period |
| Restart R or Python | – | – |
| Choose R or Python Version… | – | – |

### Find a mistake

| Command | Windows and Linux | Mac |
|---|---|---|
| Debug File, or Continue | F5 | F5 |
| Set or Remove Breakpoint | F9 | F9 |
| Set When to Pause Here… | Shift+F9 | Shift+F9 |
| Remove All Breakpoints | – | – |
| Step Over | F10 | F10 |
| Step Into | F11 | F11 |
| Step Out | Shift+F11 | Shift+F11 |

### Help while you write

| Command | Windows and Linux | Mac |
|---|---|---|
| Set Up Code Help… | – | – |
| Code Help: On or Off | – | – |
| Offer Names | Ctrl+Space | Ctrl+Space |
| Explain Name at Cursor | F1 | F1 |
| Go to Definition | F12 | F12 |
| Find All Uses of Name | Shift+F12 | Shift+F12 |
| Rename Name Everywhere… | F2 | F2 |
| Tidy Up File | Ctrl+Shift+T | Shift+Cmd+T |
| Go to Next Problem | F8 | F8 |
| Go to Previous Problem | Shift+F8 | Shift+F8 |
| Show or Hide Problems | Ctrl+Shift+M | Shift+Cmd+M |
| Undo Last Change in Closed Files | – | – |

### Agents

| Command | Windows and Linux | Mac |
|---|---|---|
| Ask an Agent… | Ctrl+L | Cmd+L |
| Review Changes | Ctrl+R | Cmd+R |
| Connect Agents… | – | – |
| Connect a Model… | – | – |
| Connect Microsoft Foundry… | – | – |
| Let Agents Use This Project: On or Off | – | – |
| What Left This Computer… | – | – |

### Servers and GitHub

| Command | Windows and Linux | Mac |
|---|---|---|
| Connect Servers… | – | – |
| Connect GitHub… | – | – |

### Panes and terminals

| Command | Windows and Linux | Mac |
|---|---|---|
| Split Screen: On or Off | Ctrl+Shift+J | Shift+Cmd+J |
| Go to Next Pane | F6 | F6 |
| Go to Previous Pane | Shift+F6 | Shift+F6 |
| Show or Hide Files | Ctrl+B | Cmd+B |
| Show or Hide Agents | Ctrl+J | Cmd+J |
| Show or Hide Results | Ctrl+Backtick | Ctrl+Backtick |
| Show or Hide Variables | – | – |
| Go to Terminal | Ctrl+Shift+Backtick | Ctrl+Shift+Backtick |
| New Terminal | – | – |
| Close Terminal | – | – |

### Plans and notes

| Command | Windows and Linux | Mac |
|---|---|---|
| New Request… | – | – |
| New Task… | Ctrl+T | Cmd+T |
| Plan with an Agent… | – | – |
| New Note… | Ctrl+Shift+N | Shift+Cmd+N |
| Add Projects to Memory Alpha… | – | – |
| Add Projects from Azure DevOps, TeamDynamix or Wrike… | – | – |
| Connect a Plan to This Board… | – | – |
| Update All Plans | – | – |
| Send Changes to Services… | – | – |

### Share and publish

| Command | Windows and Linux | Mac |
|---|---|---|
| Pull from GitHub | – | – |
| Push to GitHub | – | – |
| Share Project with Team… | – | – |
| Team Folder… | – | – |
| Deploy to Posit Connect… | Ctrl+Shift+D | Shift+Cmd+D |
| Automate Posit Connect… | – | – |

### Look and behaviour

| Command | Windows and Linux | Mac |
|---|---|---|
| Make Text Larger | Ctrl+Equals | Cmd+Equals |
| Make Text Smaller | Ctrl+Minus | Cmd+Minus |
| Use Light Appearance | – | – |
| Use Dark Appearance | – | – |
| Match the System Appearance | – | – |
| Turn Animations On or Off | – | – |
| Reopen Files with Their Project: On or Off | – | – |
| Open Markdown as a Finished Page: On or Off | – | – |

Keys that work in some places only:

| Where | Windows and Linux | Mac | What they do |
|---|---|---|---|
| Everywhere | Ctrl+1 to Ctrl+9 | Cmd+1 to Cmd+9 | Go to an open project, by the place of its tab |
| On a page | Ctrl+Z | Cmd+Z | Take back the last change |
| On a finished page | Arrows, Space, Home and End | Arrows, Space, Home and End | Move through it |
| On a finished page | Tab, then Enter | Tab, then Enter | Go to the next link, and follow it |
| In code | Ctrl+/ | Cmd+/ | Turn lines into a comment, and back |
| In code | Ctrl+click | Cmd+click | Go to where a name is written |
| On **Board**, **Git** and other pages | Esc | Esc | Close the page |
| On a map | Arrows | Arrows | Move the map |
| On a map | + and - | + and - | Get closer, or see more |
| On a map | 0 | 0 | Show everything |
| On a map | Enter | Enter | Choose the place in the middle |

## Where Chevron keeps things

You don't need this for your daily work. It helps when you move to another computer, or when somebody helps you.

| What | Windows | Mac and Linux |
|---|---|---|
| New projects | The folder `Projects` beside the program | On a Mac, `Chevron/Projects` in your home folder. On Linux, usually the same. |
| Settings, and text that wasn't saved yet | `%APPDATA%\Chevron` | `~/.config/chevron` |
| The history of what agents proposed | `%LOCALAPPDATA%\Chevron\History` | `~/.local/share/chevron/History` |
| The audit log, if you turned it on | `%LOCALAPPDATA%\Chevron\Audit Log` | `~/.local/share/chevron/Audit Log` |
| Keys and passwords | The Credential Manager of Windows | On a Mac, the keychain. On Linux, nowhere: Chevron forgets them when you close it. |

In a project itself:

| File or folder | What is in it |
|---|---|
| `README.md` | What the project is for, and a list of its files |
| `docs/user-guide.md` | The guide for people who use the result |
| `AGENTS.md` | What every agent has to know before it starts |
| `board` | The tasks, one small file for each |
| `delivery` | What was approved in a request. Don't change it. |

## What has not been tried yet

Chevron is new. These parts pass their tests, but only with pretend programs and servers so far. Look closely when you use them for the first time.

| Part | What is missing |
|---|---|
| Agents in the window | A whole task with a real account of Claude Code or GitHub Copilot |
| Chevron Agent | A real model in Microsoft Foundry or in Amazon Bedrock, and long work with one in Ollama |
| Microsoft Foundry | A real resource, and Claude Code without a key |
| Publishing | A real server with Posit Connect |
| GitHub | Signing in, connecting with a key, and sending to the real github.com or a GitHub Enterprise |
| Azure DevOps, TeamDynamix and Wrike | A real account of any of the three |
| Folders on a server | **Explorer**, agents, the board, Git, uploads and downloads on a real server |
| Maps | Windows, and folders on a server |
| The audit log | Windows and Linux |
| Tests that are kept in | Macs before macOS 27. Windows and Linux can't do this yet. |
| Agents on a server | A real one |
| Mac | Computers with an Intel processor, and systems before macOS 27 |
| Windows | Everything that is newer than the first versions, such as requests and the split screen |
| Scientific apps | A Mac, their window on Linux, and a real method from research |

## If something goes wrong

Look for the message, or for what you see. If it isn't here, ask an agent in Chevron, or the person who gave you Chevron.

### Starting and running code

| What you see | What to do |
|---|---|
| “R was not found on this computer”, or the same for Python | Install it. If you have it already, select **Choose Program…** and show Chevron where it is. |
| The wrong version of R or Python runs your code | Open the list of commands and select **Choose R or Python Version…**. |
| Code runs and runs | Press Ctrl+. (Cmd+. on a Mac) to stop it. |
| The button **Run File** is not there | Open a file with R or Python code. Other files can't run. |
| “Chevron reads maps with the R package sf, which is not installed” | Select **Copy Code**, paste it into the prompt of R and press Enter. When R is done, open the map again. |

### Files

| What you see | What to do |
|---|---|
| A window says that a file “changed on disk” | Another program saved the file after you opened it. Select **Keep My Version** or **Use the One on Disk**. |
| Chevron or the computer stopped before you saved | Start Chevron again. It brings your text back. |
| The files or the agents are gone from the window | Press Ctrl+B (Cmd+B on a Mac) for the files, and Ctrl+J (Cmd+J) for the agents. |
| You type in a README or a note, and nothing happens | It is open for reading. Select **Write** at the top of the page. |
| “Picture: … (it is not there)” on a page | The picture was moved or renamed. Select **Write** and correct its name, or put the picture back. |
| “The audit log cannot be written now” | Read the reason in the same line. Often the disk is full. Leave Chevron open until you have solved it, because it adds what happened in the meantime. |
| “Your account may not write there” during an upload | Choose another folder, or ask the people who look after the server. |
| The list of files shows only one folder of the server | That is the project. Select **Explorer** and then the name of the server to see all folders and drives. |
| A drive of the server is missing in **Explorer** | Select **All Folders** and look for it, often in `/mnt`, `/media` or `/data`. If it isn't there, the server is not connected to it. |
| “This folder doesn't answer” | The drive that it is on may be gone. Try again later, or ask the people who look after the server. |
| A server “did not answer” | Check that your VPN is on, and select **Try Again**. |
| An upload or a download stopped in the middle | Start it again. Files that arrived are complete, and nothing half-finished stays. |

### Agents

| What you see | What to do |
|---|---|
| There is no field to write to an agent | Press Ctrl+L (Cmd+L on a Mac). If no agent is switched on, the window **Connect Agents** opens. Turn on the switch under **In this window**. The button **Connect** further down is only for agents that you start in a terminal or in another editor. |
| “Claude Code is not signed in, or its sign-in has ended” | Copy the command below that sentence into a terminal and press Enter. Sign in on the page that opens. Then ask again. |
| “Claude Code ended without saying why” | Ask again. Chevron starts it anew and tells it what was said before. |
| “… did not let Claude Code in”, with Microsoft Foundry | The key has changed or ended. Open **Connect Microsoft Foundry…** and paste the new one. |
| “… has no deployment that Claude Code can use” | Compare the name in **Connect Microsoft Foundry…** with the list of deployments in the portal. |
| “… did not let Chevron Agent in with this key” | The key is wrong, or has ended. Open **Connect a Model…**, select the same place, and connect the model again with the new key. |
| “… has no model with the name …” | Compare the name with the list in the portal, in the AWS console, or with what `ollama list` shows. Then connect the model under its right name. |
| “Ollama does not answer on this computer” | Start Ollama, and ask again. |
| “Ollama lets this model read only … tokens at a time” | Give it more room. In the settings of Ollama, set the context length to 32,000 or more, and start Ollama again. |
| Copilot answers, but it doesn't see your project | Ask the administrators of your organization to turn on the policies “Copilot CLI” and “MCP servers in Copilot”. |
| Tests fail on a Mac with “Operation not permitted” or “cannot be opened” | The tests want something outside of the copy. Read what the agent wrote. If you trust it, select **Give Them Access**. |
| An agent in a terminal needs you, but the dot on its tab isn't amber | Chevron only notices if the agent rings the bell of the terminal. Look for “bell” or “notifications” in the agent's own settings. |

### Programs in Rust

| What you see | What to do |
|---|---|
| “Code Help Can't Read This Project” below a page | Select **App** on the left, then **Check**. It shows the reason, often a mistake in `Cargo.toml`. Then select the words below the page to try again. |
| “Something has changed since these tests ran” on the page **App** | The code or the numbers of R are newer than the tests. Select **Check** again. |
| A table under **Shared Data** has a red sentence | The file is missing, or it has other columns than its description. Ask whoever keeps the file, or correct the description. |

### Requests, keys and GitHub

| What you see | What to do |
|---|---|
| “The rules do not work” on the page with requests | Read the sentence below it. Often a package for R is missing, or the folder was moved. Then select **Try Again**. |
| A script no longer finds its key on Linux | Chevron forgets keys when you close it. Select **Integrations** and type the key again. |
| “The key for … is not here any more” | On Linux, Chevron forgets keys when you close it. On a Mac, you may have selected “Deny” when it asked for the key. Open **Connect a Model…** or **Connect Microsoft Foundry…** and paste the key again. |
| The server “could not sign in” during a pull or a push | Follow the steps under [How to connect GitHub with a key](#how-to-connect-github-with-a-key). Then Chevron uses the key of this computer for projects on a server, too. |
| “This project starts programs of its own” on the page **Git** | Read the list. If you know where the project comes from, select **Use Git Here**. |
| “… does not know the key of this computer yet” | Follow the steps under [How to connect GitHub with a key](#how-to-connect-github-with-a-key) from **Copy** on. The page for keys must be the one of the same server. |
| “… did not answer the way GitHub does, or your network does not let SSH through” | Ask your administrators whether SSH is open on that server. Until then, Git signs you in through its own window. |
| A push is refused | Select **Pull** first. If the main version is protected, use [a branch and a pull request](#when-the-main-version-is-protected). |

## What the words mean

- **Agent**: a program that reads your code, answers questions and proposes changes
- **Audit log**: a list of what happened in Chevron, who did it and when, to which entries are only ever added
- **Board**: the tasks of a project, in columns that show how far they are
- **Branch**: a line of work beside the main version, until both are put together
- **Business owner**: the person who decides what an app has to do. This is not the person who asked for it.
- **Chunk**: a piece of code in a report or a notebook that runs by itself
- **Commit**: a version of your project that Git keeps, with a sentence about what changed
- **Coordinate system**: the rule that says what the numbers of a place mean, such as degrees on the globe or meters from a fixed point. Two maps only fit together if both say theirs.
- **Core**: the part of a scientific app that calculates, and nothing else
- **Epic**: a part of a project that takes several tasks
- **Layer**: one file or table on a map, such as the districts. Several lie on top of each other.
- **Markdown**: a way to write text with headings, lists and links that every program can open
- **Memory Alpha**: the search across all your projects and notes
- **Milestone**: a result that people can use, often with a date
- **Project**: a folder with everything that belongs together: code, data, results and texts
- **Proposal**: a change that an agent has written and you have not decided about
- **Pull request**: a page on GitHub where somebody looks at a change before it becomes part of the main version
- **Repository**: a project with its history, as Git and GitHub keep it
- **Request**: a problem in somebody's own words, with what became of it
- **Requirement**: one thing that has to be true in the end, such as “The report shows each clinic.”
- **Script**: a file with code that runs from top to bottom
- **Seal**: a long number at the end of each entry in the audit log. It no longer fits if somebody changes the entry or one before it.
- **Terminal**: a place where you type commands instead of selecting buttons
- **Variable**: a name under which your code keeps a value or a table
