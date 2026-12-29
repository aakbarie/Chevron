# Runs the code that Chevron sends, in one lasting R session.
#
# Requests arrive on standard input, one per line: a number, "file" or "part", the file's name,
# the width of a line and the code, separated by tabs. With "given" in place of "file", the code is a list of
# changes to the environment. "names", "table" and "about" ask for the variables, a part of a table and a
# summary of one column, see chevron_tables.R. "map", "values" and "place" ask for a layer of a map, a column of it
# and the row of one shape, see chevron_maps.R. "debug" runs a file and pauses where "marks" says, see
# chevron_debug.R. Results leave on standard output. Lines that start with the character 036 carry messages for
# Chevron; everything else is what the code printed.

local({
  escape <- function(x) {
    x <- gsub("\\", "\\\\", enc2utf8(paste(x, collapse = "\n")), fixed = TRUE)
    x <- gsub("\r", "\\r", x, fixed = TRUE)
    gsub("\n", "\\n", x, fixed = TRUE)
  }
  unescape <- function(x) {
    # Double backslashes are set aside first, so that they cannot join up with an n behind them.
    x <- gsub("\\\\", "\001", x, fixed = TRUE)
    x <- gsub("\\n", "\n", x, fixed = TRUE)
    x <- gsub("\\t", "\t", x, fixed = TRUE)
    x <- gsub("\\r", "\r", x, fixed = TRUE)
    gsub("\001", "\\", x, fixed = TRUE)
  }
  tell <- function(kind, text = "") {
    # Code can keep what is printed for itself, as capture.output() does. Messages go another way then.
    to <- if (sink.number() > 0L) stderr() else stdout()
    cat("\036", kind, " ", escape(text), "\n", sep = "", file = to)
    flush(to)
  }

  # Plots are drawn on a device without a file. Its contents are copied into a picture when a
  # new page starts or the code is done, so lines() still works in a later run.
  ours <- 0L
  started <- FALSE
  shown <- NULL
  pending <- NULL
  drawing <- function() started && ours > 0L && grDevices::dev.cur() == ours
  capture <- function() {
    if (drawing()) {
      plot <- grDevices::recordPlot()
      if (!identical(plot[[1]], shown)) pending <<- plot
    }
  }
  emit <- function() {
    if (is.null(pending)) return(invisible())
    plot <- pending
    shown <<- plot[[1]]
    pending <<- NULL
    back <- grDevices::dev.cur()
    file <- tempfile("chevron-plot-", fileext = ".png")
    # R for the Mac has cairo as well, but that only works for people who installed XQuartz.
    type <- if (capabilities("aqua")) "quartz" else if (capabilities("cairo")) "cairo" else getOption("bitmapType", "windows")
    grDevices::png(file, width = 1400, height = 1000, res = 200, type = type)
    tryCatch(grDevices::replayPlot(plot), finally = {
      grDevices::dev.off()
      if (back > 1L) grDevices::dev.set(back)
    })
    tell("image", normalizePath(file, "/"))
  }
  before_page <- function(...) {
    # With several plots on one page, only the first of them starts a new page.
    if (drawing()) {
      capture()
      emit()
    }
  }
  options(
    device = function(...) {
      grDevices::pdf(NULL, width = 7, height = 5)
      grDevices::dev.control(displaylist = "enable")
      ours <<- grDevices::dev.cur()
      started <<- FALSE
      shown <<- NULL
    }
  )
  setHook("before.plot.new", function(...) if (graphics::par("page")) before_page())
  setHook("before.grid.newpage", before_page)
  setHook("plot.new", function(...) started <<- TRUE)
  setHook("grid.newpage", function(...) started <<- TRUE)
  repos <- getOption("repos")
  if (identical(unname(repos["CRAN"]), "@CRAN@")) {
    repos["CRAN"] <- "https://cloud.r-project.org"
    options(repos = repos)
  }

  describe <- function(what, condition) {
    call <- conditionCall(condition)
    # Code at the top level is called by the line below, which means nothing to anyone else.
    if (identical(call, quote(eval(expressions[[i]], envir)))) call <- NULL
    place <- if (is.null(call)) "" else paste0(" in ", deparse(call, nlines = 1L)[1])
    paste0(what, place, ": ", conditionMessage(condition))
  }

  # `prepare` can change the expressions, and `before` is called in front of each.
  run <- function(name, code, envir = globalenv(), prepare = identity, before = identity) {
    code <- strsplit(code, "\n", fixed = TRUE)[[1]]
    expressions <- tryCatch(
      parse(text = code, keep.source = TRUE, srcfile = srcfilecopy(name, code)),
      error = function(e) stop(conditionMessage(e), call. = FALSE)
    )
    expressions <- prepare(expressions)
    for (i in seq_along(expressions)) {
      before(i)
      result <- withVisible(eval(expressions[[i]], envir))
      if (result$visible) {
        if (isS4(result$value)) methods::show(result$value) else print(result$value)
      }
      capture()
    }
  }

  # A change is NAME=value, or only a name for what has to go.
  give <- function(changes) {
    for (change in strsplit(changes, "\n", fixed = TRUE)[[1]]) {
      sign <- regexpr("=", change, fixed = TRUE)
      if (sign < 0L) {
        Sys.unsetenv(change)
      } else {
        value <- list(unescape(substring(change, sign + 1L)))
        names(value) <- substr(change, 1L, sign - 1L)
        do.call(Sys.setenv, value)
      }
    }
  }

  # The parts that look at variables, read maps and pause code are only there once they are needed.
  shelf <- list()
  part <- function(name) {
    if (is.null(shelf[[name]])) {
      own <- sub("^--file=", "", grep("^--file=", commandArgs(), value = TRUE)[1L])
      new <- new.env(parent = baseenv())
      sys.source(file.path(dirname(gsub("~+~", " ", own, fixed = TRUE)), name), envir = new)
      new$session <- tools
      shelf[[name]] <<- new
    }
    shelf[[name]]
  }
  forget <- function() if (!is.null(shelf$chevron_tables.R)) shelf$chevron_tables.R$forget()

  # An error that was shown already, where the code paused because of it.
  known <- NULL
  failed <- function(e) {
    if (identical(e, known)) return(invisible())
    text <- if (inherits(e, "simpleError") || is.null(conditionCall(e))) describe("Error", e) else conditionMessage(e)
    tell("error", text)
  }
  attempt <- function(step) {
    tryCatch(
      withCallingHandlers(
        step,
        message = function(m) {
          tell("note", conditionMessage(m))
          invokeRestart("muffleMessage")
        },
        warning = function(w) {
          tell("note", paste0(describe("Warning", w), "\n"))
          tryInvokeRestart("muffleWarning")
        }
      ),
      error = failed,
      interrupt = function(i) tell("error", "Stopped")
    )
  }
  plots <- function() {
    tryCatch({
      capture()
      emit()
    }, error = function(e) tell("error", describe("The plot could not be shown", e)))
  }

  columns <- ""
  input <- file("stdin", open = "r", encoding = "UTF-8")
  # The next request, once everything that does not run any code is done.
  hear <- function(envir) {
    while (length(line <- readLines(input, n = 1L, warn = FALSE)) > 0L) {
      parts <- strsplit(line, "\t", fixed = TRUE)[[1]]
      if (parts[1] == "stop") return(list(kind = "stop"))
      if (parts[4] != columns) {
        columns <<- parts[4]
        options(width = min(max(as.integer(columns), 40L), 400L))
      }
      code <- unescape(paste(parts[-(1:4)], collapse = "\t"))
      if (parts[2] == "given") {
        give(code)
      } else if (parts[2] == "marks") {
        part("chevron_debug.R")$take_marks(code)
      } else if (parts[2] %in% c("names", "table", "about")) {
        part("chevron_tables.R")$look(parts[2], unescape(parts[3]), code, envir, tell)
      } else if (parts[2] %in% c("map", "values", "place")) {
        part("chevron_maps.R")$look(parts[2], unescape(parts[3]), code, envir, tell)
      } else {
        return(list(kind = parts[2], number = parts[1], name = unescape(parts[3]), code = code))
      }
    }
    list(kind = "end")
  }

  # Tell where the code is, and answer questions until it may go on. Each environment belongs to a function.
  pause <- function(text, environments) {
    if (!startsWith(text, "step")) plots()
    chosen <- 1L
    forget()
    tell("paused", text)
    repeat {
      asked <- hear(environments[[chosen]])
      forget()
      if (asked$kind == "go") return(asked$code)
      if (asked$kind == "end") quit("no", runLast = FALSE)
      if (asked$kind == "stop") invokeRestart("chevron_stop")
      if (asked$kind == "frame") {
        chosen <- min(max(as.integer(asked$code) + 1L, 1L), length(environments))
      } else {
        step <- function() attempt(run(asked$name, asked$code, environments[[chosen]]))
        # What the code around it keeps for itself does not include this.
        if (sink.number() > 0L) tell("out", c(utils::capture.output(step()), "")) else step()
        tell("done", asked$number)
      }
    }
  }
  # The path that Chevron knows a file by. The folder can go by several names, such as that of a link.
  folder <- getwd()
  given <- Sys.getenv("PWD")
  if (.Platform$OS.type != "windows" && nzchar(given) && identical(normalizePath(given, mustWork = FALSE), normalizePath(folder))) folder <- given
  real <- normalizePath(folder, "/")
  known_as <- function(path) {
    path <- normalizePath(path, "/", mustWork = FALSE)
    if (startsWith(path, paste0(real, "/"))) path <- paste0(folder, substring(path, nchar(real) + 1L))
    if (.Platform$OS.type == "windows") gsub("/", "\\", path, fixed = TRUE) else path
  }
  tools <- list(run = run, pause = pause, part = part, known = known_as, failed = function(e) {
    failed(e)
    known <<- e
  })

  tell("ready", paste(R.version$major, R.version$minor, sep = "."))
  while ((asked <- hear(globalenv()))$kind != "end") {
    # Anything else came just after the end of what it was about.
    if (!asked$kind %in% c("file", "part", "debug")) next
    forget()
    known <- NULL
    withRestarts(
      attempt(if (asked$kind == "debug") part("chevron_debug.R")$run(asked$name, asked$code) else run(asked$name, asked$code)),
      chevron_stop = function() tell("error", "Stopped")
    )
    plots()
    tell("done", asked$number)
  }
})
