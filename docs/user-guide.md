# How to Use Chevron

Chevron is an editor for R, Python and Rust. You write and run code in it, and coding agents can work beside you. Nothing that an agent writes is saved before you have accepted it.

## What you need

- Windows 10 or 11, a Mac, or Linux
- R or Python, if you want to run code. Requests need R as well.
- Rust, if you want to write a program in it. A scientific app needs R as well. Rust needs no administrator.
- Git, if you want to work with GitHub
- An account on a Linux server, if you want to work there
- Claude Code or GitHub Copilot with an account of your own, if you want to work with an agent

[Run it](../README.md#run-it) in the README says how to install Chevron.

On a Mac, press Cmd where this guide says Ctrl. If a key such as F5 does something else there, hold Fn as well.

## First steps

1. Start Chevron and select **New Project…**.
2. Type a name, and one sentence about what the project is for. In the third field, type what should be ready first, or leave it empty.
3. Select a kind, such as **R Analysis**. The list beside it shows every file that Chevron will create.

   ![The window for a new project, with a name, a sentence, the kinds of projects and a list of files](images/new-project.png)

4. Select **Create Project**. The project opens, with its files on the left.

If you have a folder with code already, select **Open Folder…** instead. Chevron changes nothing in it.

## How to run code

1. In the list of files, select a script.
2. Put the cursor into a line and press Ctrl+Enter. In a new folder, Chevron asks before it starts a program for the first time. Select **Start R** or **Start Python**.
3. Look at the result below the page. The cursor is at the next statement already, so you can press Ctrl+Enter again.

   ![An R script with three selected lines, and the plot they drew below it](images/results.png)

4. To run the whole file, press Ctrl+Shift+Enter.

To stop code that takes too long, press Ctrl+. (the full stop). Python keeps your variables. R loses them.

## How to look at a table

1. In the list beside the results, select the name of a table. For a table in a file, select the `.csv` file in the list of files.
2. To sort the table, select the name of a column. Select it again for the opposite order.
3. To see only some rows, type a word into **Rows that contain…**.

   ![A table sorted by waiting time that shows only the rows with the word harbour](images/table.png)

Looking at a table never changes it.

## How to find a mistake step by step

Use this when code runs but does something you don't expect.

1. Click beside the number of a line. A red dot shows that the code will pause there.
2. Press F5. The code runs until it reaches that line.
3. Look at the variables on the right. To try something, type code into the field at the bottom. It sees the same variables.

   ![Code that is paused at line 6, with the values of its variables below](images/paused.png)

4. To go one line further, select **Step Over**. To run on, select **Continue**.

## How to let an agent change your code

1. In the agents' column on the right, select **Ask an Agent…**. The first time, Chevron asks who should answer. Select Claude Code or GitHub Copilot.
2. Write what you want into the field at the bottom of the column, and press Enter. The column shows what the agent reads and says.

   ![The agents' column, with a question and what the agent has done so far](images/agent-works.png)

3. When the agent proposes changes, press Ctrl+R. The page shows each file: what goes is red, and what comes is green.
4. If the page says that the change is not tested yet, select **Run Tests**. This runs what the agent wrote, so read it first.

   ![Two changed files, and above them the sentence: All 42 tests pass with this change](images/review.png)

5. If the page says that a file has hidden characters in it, look for the red marks in the changes. Such characters don't show in most programs, and can make code look different from what it does. Select **Reject** if you don't know why they are there.
6. Select **Accept** or **Reject** for each file. Accepted changes are saved at once.

## How to see code, a terminal and agents side by side

1. At the top right of the page, select the button with three panes. Its name is **Split Screen**.
2. Now code is at the top, a terminal is below it, and agents are on the right. Each of the three has tabs.

   ![Code above a terminal on the left, and on the right two conversations with agents as tabs, with a cloud in a ring](images/split.png)

3. To start another conversation, select the + above the agents. To go back to an earlier one, select its tab.
4. Look at the ring above the box where you write. A cloud drifts in it while the agent works, and flickers while it writes. If the mark on the ring is amber, the agent waits for you.
5. To make one of the three larger, drag the edge between them.
6. To go from one to the next without the mouse, press F6.

To go back to a single page, select **Split Screen** again. Your terminals and agents go on.

## How to work on several projects at once

You don't need a window for each project. They can all be open in this one, and they go on working while you look at another.

1. Above the list of files, select the name of your project. Then select another project, or **Open Folder…**.
2. Look at the top of the window. Each project has a tab there now.

   ![Four open projects as tabs with coloured dots, and the agents of all of them on the right](images/projects.png)

3. To go to a project, select its tab, or press Ctrl and the number of its place, such as Ctrl+2.
4. Watch the dots on the tabs. Amber means that the project needs you, red that something is working there, and grey that something was finished.
5. To see who works on what, look at the agents' column. It lists the agents of all your projects. Select one to go to its project. In the split screen, the others are behind the arrow above the agents.

To close a project, point at its tab and select the cross. If something isn't saved or still running, Chevron asks first. When you start Chevron the next time, your tabs are there again.

## How to work on a server

Use this when your files or your data are on a Linux server. The code runs there, and you see the results here.

1. At the top right, select the three dots, and then **Connect Servers…**.
2. Select **Add a Server…** and type its name. If your user name is a different one there, put it in front, such as `ana@server01`.
3. Type the folder, and leave **Stay connected** switched on. Select **Connect**.
4. If Chevron asks whether you trust the server, compare the line it shows with the one from your administrators. If it asks for a password, type it.

The folder opens like any other project. When you start Chevron the next time, it connects by itself and your projects on the server are there again.

To see how your servers are doing, open **Connect Servers…** again:

![Four servers with a switch each: one is connected, one can't be reached, and one needs you](images/servers.png)

- “Can't be reached” means that Chevron goes on trying by itself. Often a VPN is switched off.
- **Needs you** means that the server didn't let you in. Select **Try Now** to enter your password again.
- To stop staying connected, switch the server off.

Agents, the board and the Git page don't work for projects on a server yet.

## How to connect GitHub

Do this once for each server, such as github.com or the GitHub Enterprise of your organisation. Then you can copy, push and pull without signing in.

1. At the top right, select the three dots, and then **Connect GitHub…**.
2. Type the server the way it stands in your browser, such as `github.example.org`.

   ![The window Connect GitHub, with the name of a server and two keys of this computer](images/github.png)

3. If the window says that there is no key yet, select **Make a Key…** and choose a passphrase. It may stay empty.
4. Select **Copy** beside a key, and then **Open the Page for Keys**. Your browser opens.
5. On that page, select “New SSH key”, type a title such as the name of your computer, paste the key and save it. If you see “Configure SSO” beside the new key, select it and authorise your organisation.
6. Go back to Chevron and select **Connect**. The window shows the account that answers.

Now **Push** and **Pull** on the Git page use the key, also for projects that you have already.

## How to turn a problem into a plan

Use this when somebody needs something new and nobody has written down yet what it has to do. It needs R, and the folder of req_auto with the questions of your organization.

The first time, Chevron asks for that folder:

1. On the left, select **Requests**.
2. Select **Choose Folder…**, and choose the folder of req_auto.
3. Select **Use This Folder**. The list of requests opens.

To ask for something:

1. Select **New Request**. The first page asks what the problem is.
2. Answer in your own words, and select **Continue** after each question. The last page shows all your answers.
3. Select **Submit Request**. The requirements are drafted now. This can take some minutes, and you can go on with something else.

To decide, which somebody else has to do:

1. In the list, select the request. It shows what was drafted.
2. Select **Confirm** or **Reject** for each requirement. To change its words first, select **Reword or Add a Note**.

   ![A request with three requirements, and buttons to confirm or reject each one](images/request.png)

3. Look at **Done when**. It says how somebody can tell that the requirement is met. You can add an example, as shown below.
4. Type your name into the field below the requirements.
5. Select **Approve Request**. A plan with steps appears after a while.

To add an example, which the finished app then has to get right:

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

If the request changes something that was approved before:

1. Look at **Earlier Requests**, and choose the request that this one changes.
2. In the list below, tick each check that no longer counts. All others still count.

To begin the work:

1. Open the project that the request is for.
2. On the left, select **Requests**, and then the request.
3. Select the blue button with the name of your project. The board opens with the new tasks.

What was approved is in the project now too, in the folder `delivery`. Leave that file as it is. Slipway checks the app against it before a release.

To let Slipway know about the request, once the project has a file named `slipway.toml`:

1. On the left, select **Requests**, and then the request.
2. Look at **Before a Release**. It says what is still missing.
3. Select **List It for Slipway**. If Slipway then says that it doesn't know `requests`, it is an older one and needs an update.

Later, the page of the request shows how far the tasks for each requirement are. To change something that is approved, select **Ask for a Change**.

Agents see the tasks and the requirements. If a requirement quotes somebody, reword it before you approve it. Newer rules refuse the approval until you do.

## How to let an agent plan the work

You say what you want, and an agent proposes the milestones, epics and tasks.

1. On the left, select **Board**.
2. If the board is empty, type what should be ready first. Then select the blue button that begins with "Plan with".
3. If Chevron asks who should plan this, select Claude Code or GitHub Copilot.
4. Wait for the plan. The board shows what the agent is doing.
5. Untick what you don't want, and select the blue button that adds the rest to the board.

   ![A plan from Claude Code on the board, with a tick beside each milestone, epic and task](images/plan.png)

Nothing is added before the last step. To get a different plan, select **Ask for Changes…** and say what should be different.

If the board has tasks already, select **Plan…** at the top. To plan only one milestone or epic, select it first.

A new project is planned as soon as you create it, if an agent works in Chevron already. To plan it yourself, turn the switch off in the New Project window.

## How to plan the work yourself

1. On the left, select **Board**.
2. Type a task into **Add a task…** and press Enter.
3. Drag the task to another column when its state changes.

   ![A board with four columns, from To Do to Done, and two milestones above them](images/board.png)

Agents can take tasks from the board. They put finished work into **Review**, and only you can move it to **Done**.

## How to keep keys out of your code

1. On the left, select **Integrations**.
2. Select **Add Integration…**, then the kind of key.
3. Type the key, and choose the projects that may use it. The window shows the line of code that reads it.

   ![A list of integrations, each with the names of its variables and a switch](images/integrations.png)

Your scripts find the key in their environment. Agents see neither the key nor its name.

## How to find something in all projects

1. On the left, select **Memory Alpha**.
2. Type what you are looking for into **Search all projects and notes**.

Without a search, the page shows which of your projects belong together.

![Projects in four groups, with lines between those that have something in common](images/memory-alpha.png)

Memory Alpha is best for a question, such as how you handled something before. For an exact word or name:

1. Press Ctrl+Shift+F and type the word.
2. At the top right, select **All Projects**.
3. Select a line to open its file there.

![Places with the same word in the files of several projects](images/search.png)

## How to publish an app or a report

1. Open the project and select **Deploy** at the top.
2. The first time, type the address of your Posit Connect server and your key.
3. Check the list of files. Data goes only if you tick it, and files with passwords never go.

   ![The window before publishing, with every file that goes to the server](images/deploy.png)

4. Select **Deploy**. At first, only you can open the result.

## How to write a program in Rust

1. Select **New Project…** and the kind **Rust Program**. Type a name, and select **Create Project**.
2. On the left, select **App**.

   ![The page App with the parts Code and Program, and the sentence: All 2 tests pass](images/rust.png)

3. If the page offers **Get Rust**, select it, and follow the page that opens in your browser. Then come back to Chevron.
4. Select **Check**. Wait for the sentence that says whether the tests pass. If one fails, select the line beside it to go there.
5. Select **Run**. The terminal below shows what the program prints.
6. To give the program to somebody else, select **Build for Others**. The page then says where it is.

If you have a project in Rust already, open its folder. The page **App** is there as well.

To see names while you type, and mistakes in the code:

1. Open a file that ends in `.rs`, and select **Set Up Code Help…** below the page.
2. Read what the window says. If you trust the project, select **Start**.
3. Wait until **Reading the project…** below the page is gone. For a small project, that takes less than ten seconds.
4. Save the file to have the compiler look at it. A wavy line shows each mistake. Point at it to read what is wrong.

## How to turn research into an app

Use this when a calculation in R should become a page or a program for other people. One version of it stays right: the one in R.

1. Select **New Project…** and the kind **Scientific App**. Type a name, and select **Create Project**.
2. On the left, select **App**. The page shows four parts from top to bottom. The blue button is always the next step.

   ![The page App, with Research, Core, App and Shared Data below each other](images/app.png)

3. If the page offers **Get Rust**, select it, and follow the page that opens in your browser. Then come back to Chevron.
4. Select **Check**. The first time takes some minutes, because everything is built. Wait for the sentence “It finds the same as R”.
5. Select **Open in Browser**. If the page offers **Get It** first, select that. It adds what Rust needs to build for browsers.
6. To give the app to somebody else, select **Build for Others**. Then hand over the folder `desktop` together with `shared` and the data.

The example has made-up numbers. To put your own method in its place, change `research/estimate.R` first, and run it with the button beside **Research**. Then change `core/src/lib.rs`, or let an agent do it, until **Check** says again that both find the same.

If the numbers differ, the page shows what R has found and what the core has found. R is right.

## How to write a guide like this one

1. On the left, select **Guide**.
2. If the project has no guide yet, select **Start the Guide**.
3. Select the request to your agent above the page, and send it. The agent proposes a text, and you review it like any other change.
4. Where a picture is missing, press Windows+Shift+S, or Ctrl+Shift+Cmd+4 on a Mac, and select the part of the screen that matters. Then select **Paste Picture**.

   ![A user guide with numbered steps and a picture](images/guide.png)

## If something goes wrong

| What you see | What to do |
|---|---|
| “R was not found on this computer”, or the same for Python | Install it. If you have it already, select **Choose Program…** and show Chevron where it is. |
| A window says that a file “changed on disk” | Another program saved the file after you opened it. Select **Keep My Version** or **Use the One on Disk**. |
| “Claude Code ended without saying why” | Ask again. Chevron starts it anew and tells it what was said before. |
| Copilot answers, but it doesn't see your project | Ask the administrators of your organisation to turn on the policies “Copilot CLI” and “MCP servers in Copilot”. |
| “… does not know the key of this computer yet” in **Connect GitHub** | Follow the steps under [How to connect GitHub](#how-to-connect-github) from **Copy** on. The page for keys must be the one of the same server. |
| “… did not answer the way GitHub does, or your network does not let SSH through” | Ask your administrators whether SSH is open on that server. Until then, select **Disconnect** if the server is in the list, and Git signs you in through its own window. |
| Chevron or the computer stopped before you saved | Start Chevron again. It brings your text back. |
| “The rules do not work” on the page with requests | Read the sentence below it. Often a package for R is missing, or the folder was moved. Then select **Try Again**. |
| An agent in a terminal needs you, but the dot on its tab isn't amber | Chevron only notices if the agent rings the bell of the terminal. Look for “bell” or “notifications” in the agent's own settings. |
| “Code Help Can't Read This Project” below a Rust page | Select **App** on the left, then **Check**. It shows the reason, often a mistake in `Cargo.toml`. Then select the words below the page to try again. |
| “Something has changed since these tests ran” on the page **App** | The code or the numbers of R are newer than the tests. Select **Check** again. |
| A table under **Shared Data** has a red sentence | The file is missing, or it has other columns than its description. Ask whoever keeps the file, or correct the description. |
| The wrong version of R or Python runs your code | Press Ctrl+Shift+P and select **Choose R or Python Version…**. |

## What the words mean

- **Agent**: a program that reads your code, answers questions and proposes changes
- **Core**: the part of a scientific app that calculates, and nothing else
- **Epic**: a part of a project that takes several tasks
- **Business owner**: the person who decides what an app has to do. This is not the person who asked for it.
- **Milestone**: a result that people can use, often with a date
- **Memory Alpha**: the search across all your projects and notes
- **Proposal**: a change that an agent has written and you have not decided about
- **Request**: a problem in somebody's own words, with what became of it
- **Requirement**: one thing that has to be true in the end, such as “The report shows each clinic.”
