# Runs the tests of a project for Chevron, or only looks whether R can read some code.
#
# What to do arrives on standard input, one thing per line. "syntax" comes first if nothing may run, and then each
# line has a file's name and its text, separated by a tab. "tests" comes first otherwise, and then each line can name
# a test file to run alone ("only") or a file with changes ("changed"). R is started in the folder that the tests run
# in, which is a copy of the project. CHEVRON_PROJECT has the path of the original, for the packages in there.
#
# Tests that are kept in cannot read the files that say where packages are. So "places" asks for that before, and
# CHEVRON_LIBRARIES has the answer.
#
# What there is to say leaves on standard output, in lines that start with the character 036.

local({
  escape <- function(x) {
    x <- gsub("\\", "\\\\", enc2utf8(paste(as.character(x), collapse = "\n")), fixed = TRUE)
    x <- gsub("\r", "\\r", x, fixed = TRUE)
    x <- gsub("\n", "\\n", x, fixed = TRUE)
    gsub("\t", "\\t", x, fixed = TRUE)
  }
  unescape <- function(x) {
    # Double backslashes are set aside first, so that they cannot join up with an n behind them.
    x <- gsub("\\\\", "\001", x, fixed = TRUE)
    x <- gsub("\\n", "\n", x, fixed = TRUE)
    x <- gsub("\\t", "\t", x, fixed = TRUE)
    x <- gsub("\\r", "\r", x, fixed = TRUE)
    gsub("\001", "\\", x, fixed = TRUE)
  }
  tell <- function(...) {
    # Tests can keep what is printed for themselves. Messages go another way then.
    to <- if (sink.number() > 0L) stderr() else stdout()
    cat("\036", paste(vapply(list(...), escape, ""), collapse = "\t"), "\n", sep = "", file = to)
    flush(to)
  }

  input <- file("stdin", "r", encoding = "UTF-8")
  asked <- readLines(input, warn = FALSE)
  close(input)
  fields <- strsplit(asked[-1L], "\t", fixed = TRUE)
  of_kind <- function(kind) unlist(lapply(fields, function(f) if (identical(f[1L], kind)) f[2L]))

  syntax <- function() {
    for (one in fields) {
      text <- if (length(one) > 1L) unescape(paste(one[-1L], collapse = "\t")) else ""
      tryCatch(parse(text = text, keep.source = FALSE, encoding = "UTF-8"), error = function(e) {
        # Such as "<text>:3:5: unexpected symbol", and then the code around it.
        first <- strsplit(conditionMessage(e), "\n", fixed = TRUE)[[1L]][1L]
        line <- suppressWarnings(as.integer(sub("^<text>:([0-9]+):.*$", "\\1", first)))
        tell("wrong", one[1L], if (is.na(line)) 1L else line, sub("^<text>:[0-9]+:[0-9]+: *", "", first))
      })
    }
  }

  # R was started without the files that can hold passwords. Where packages are is all that counts from those.
  find_packages <- function() {
    known <- Sys.getenv("CHEVRON_LIBRARIES")
    if (nzchar(known)) return(.libPaths(strsplit(known, .Platform$path.sep, fixed = TRUE)[[1L]]))
    project <- Sys.getenv("CHEVRON_PROJECT")
    files <- c(Sys.getenv("R_ENVIRON_USER"), file.path(project, ".Renviron"), path.expand("~/.Renviron"))
    lines <- unlist(lapply(files[file.exists(files) & nzchar(files)], readLines, warn = FALSE))
    lines <- grep("^\\s*R_LIBS(_USER|_SITE)?\\s*=", lines, value = TRUE)
    places <- gsub("^['\"]|['\"]$", "", trimws(sub("^[^=]*=", "", lines)))
    places <- path.expand(as.character(unlist(strsplit(places, .Platform$path.sep, fixed = TRUE))))
    minor <- paste(R.version$major, sub("\\..*$", "", R.version$minor), sep = ".")
    usual <- if (.Platform$OS.type == "windows") file.path(Sys.getenv("LOCALAPPDATA"), "R", "win-library", minor) else
      path.expand(file.path("~", "R", paste0(R.version$platform, "-library"), minor))
    places <- c(places, usual)
    # The ones that renv keeps in the project go first.
    own <- list.dirs(file.path(project, "renv", "library"), recursive = TRUE)
    own <- own[basename(own) == R.version$platform & grepl(paste0("(^|[/-])R-", minor, "/"), own)]
    .libPaths(c(own, places, .libPaths()))
  }

  places <- function() {
    find_packages()
    tell("home", R.home())
    for (place in .libPaths()) tell("library", place)
  }

  # What lintr has to say, if the project uses it.
  remarks <- function(changed) {
    changed <- as.character(changed)
    changed <- changed[grepl("[.][rR]$", changed) & file.exists(changed)]
    if (!file.exists(".lintr") || !requireNamespace("lintr", quietly = TRUE)) return(invisible())
    for (name in changed) {
      for (one in tryCatch(lintr::lint(name, cache = FALSE), error = function(e) list())) tell("remark", name, one$line_number, one$message)
    }
  }

  follow <- function() {
    file <- ""
    state <- "passed"
    line <- 0L
    message <- ""
    depth <- 0L
    any <- FALSE
    called <- function(test) if (length(test) && nzchar(test[1L])) paste(test, collapse = " / ") else "Code outside of a test"
    say <- function(test) {
      tell("test", state, called(test), file.path("tests/testthat", file), line, substr(message, 1L, 2000L))
      state <<- "passed"
      line <<- 0L
      message <<- ""
      any <<- FALSE
    }
    R6::R6Class("ChevronReporter", inherit = testthat::Reporter, public = list(
      start_file = function(filename) file <<- filename,
      start_test = function(context, test) depth <<- depth + 1L,
      add_result = function(context, test, result) {
        any <<- TRUE
        at <- result$srcref
        at <- if (is.null(at)) 0L else as.integer(at)[1L]
        if (inherits(result, c("expectation_failure", "expectation_error"))) {
          if (state != "failed") {
            line <<- at
            message <<- gsub("\033\\[[0-9;]*m", "", conditionMessage(result))
          }
          state <<- "failed"
        } else if (inherits(result, "expectation_skip") && state == "passed") {
          state <<- "skipped"
        }
        if (line == 0L) line <<- at
        # What goes wrong between two tests belongs to none of them.
        if (depth == 0L && state == "failed") say(test)
      },
      end_test = function(context, test) {
        depth <<- max(depth - 1L, 0L)
        # A group of tests has no result of its own.
        if (any) say(test)
      }
    ))$new()
  }

  tests <- function() {
    find_packages()
    if (!requireNamespace("testthat", quietly = TRUE)) return(tell("lacks", "testthat"))
    only <- of_kind("only")
    if (is.null(only)) remarks(of_kind("changed"))
    tell("tool", sprintf("testthat %s, R %s", utils::packageVersion("testthat"), getRversion()))
    package <- tryCatch(unname(read.dcf("DESCRIPTION", "Package")[1L, 1L]), error = function(e) NA, warning = function(w) NA)
    filter <- if (!is.null(only)) {
      names <- gsub("([][{}()+*^$|\\\\?.])", "\\\\\\1", sub("[.][rR]$", "", sub("^test[-_]?", "", basename(only))))
      paste0("^(test[-_]?)?(", paste(names, collapse = "|"), ")$")
    }
    given <- list("tests/testthat", filter = filter, reporter = follow(), stop_on_failure = FALSE, stop_on_warning = FALSE)
    given <- c(given, if (is.na(package)) list(load_package = "none") else list(package = package, load_package = "source"))
    tryCatch(do.call(testthat::test_dir, given), error = function(e) tell("failed", conditionMessage(e)))
  }

  options(cli.num_colors = 1L, crayon.enabled = FALSE, width = 100L)
  if (identical(asked[1L], "syntax")) syntax()
  if (identical(asked[1L], "places")) places()
  if (identical(asked[1L], "tests")) tests()
  tell("done")
})
