# Pauses R code where the user marked it, and goes through it step by step.
#
# Belongs to chevron_session.R, which loads it when something is debugged for the first time. Every statement of the
# file gets a call in front of it, which knows the line. The functions print the way they were written. While the code
# is paused, "go" lets it go on, "frame" picks one of the functions that are underway, and everything else that
# Chevron asks is about the variables of that function.

# ---- The statements of all files, one number for each

files <- list()
file_of <- first <- last <- integer()
armed <- logical()
conditions <- list()
marks <- list()

same <- function(path) {
  path <- suppressWarnings(normalizePath(path, "/", mustWork = FALSE))
  if (.Platform$OS.type == "windows") tolower(path) else path
}

add <- function(file, from, to) {
  id <- length(first) + 1L
  file_of[id] <<- file
  first[id] <<- as.integer(from)
  last[id] <<- as.integer(to)
  id
}

is_block <- function(e) is.call(e) && identical(e[[1L]], as.name("{"))

# Put a call in front of every statement in an expression.
prepare <- function(e, file, data) {
  if (!is.call(e)) return(e)
  if (is.symbol(e[[1L]])) {
    word <- as.character(e[[1L]])
    # Code that is only looked at stays the way it is.
    if (word %in% c("quote", "bquote", "expression", "substitute", "~")) return(e)
    if (word == "function") {
      body <- prepare(e[[3L]], file, data)
      place <- if (length(e) > 3L) as.integer(e[[4L]])
      if (!is_block(e[[3L]]) && length(place) == 8L) {
        id <- add(file, start_of_body(data, place), place[3L])
        body <- as.call(list(as.name("{"), as.call(list(arrive, id)), body))
      }
      e[3L] <- list(body)
      return(e)
    }
    places <- attr(e, "srcref")
    if (word == "{" && length(places) == length(e)) {
      out <- vector("list", 2L * length(e) - 1L)
      out[[1L]] <- e[[1L]]
      new <- places[1L]
      for (i in seq_along(e)[-1L]) {
        place <- places[[i]]
        id <- add(file, place[1L], place[3L])
        out[[2L * i - 2L]] <- as.call(list(arrive, id))
        out[2L * i - 1L] <- list(prepare(e[[i]], file, data))
        new <- c(new, places[i], places[i])
      }
      out <- as.call(out)
      attributes(out) <- attributes(e)
      attr(out, "srcref") <- new
      return(out)
    }
  }
  for (i in seq_along(e)) if (is.call(e[[i]])) e[[i]] <- prepare(e[[i]], file, data)
  e
}

# The line on which a function without braces has its code.
start_of_body <- function(data, place) {
  head <- which(data$line1 == place[1L] & data$col1 == place[5L] & data$text %in% c("function", "\\"))
  if (!length(head)) return(place[1L])
  inside <- data[data$parent == data$parent[head[1L]], ]
  inside$line1[nrow(inside)]
}

# Read a file, and give its statements back with the calls in them.
study <- function(path, code, expressions) {
  # Functions from an earlier run can still be around. Marks are only for the latest.
  for (old in which(vapply(files, function(f) f$same, "") == same(path))) files[[old]]$same <<- ""
  file <- length(files) + 1L
  files[[file]] <<- list(path = path, same = same(path), code = code)
  data <- utils::getParseData(expressions)
  if (is.null(data)) data <- data.frame(line1 = integer(), col1 = integer(), text = character(), parent = integer())
  places <- attr(expressions, "srcref")
  ids <- integer()
  steps <- vector("list", length(expressions))
  for (i in seq_along(expressions)) {
    ids[i] <- add(file, places[[i]][1L], places[[i]][3L])
    steps[i] <- list(prepare(expressions[[i]], file, data))
  }
  arm()
  list(ids = ids, steps = steps)
}

# Find the statements that the marks are about.
arm <- function() {
  armed <<- logical(length(first))
  conditions <<- list()
  names <- vapply(files, function(f) f$same, "")
  for (mark in marks) {
    file <- match(mark$same, names)
    id <- if (!is.na(file)) settle(which(file_of == file), mark$line, files[[file]]$code)
    if (length(id)) {
      armed[id] <<- TRUE
      if (nzchar(mark$condition)) conditions[[as.character(id)]] <<- mark$condition
    }
  }
}

settle <- function(ids, line, code) {
  # A short function on the same line comes after the statement that it is in.
  exact <- ids[first[ids] == line]
  if (length(exact)) return(min(exact))
  around <- ids[first[ids] < line & last[ids] >= line]
  around <- around[first[around] == max(first[around], 0L)]
  if (length(around) && !grepl("^[[:space:]})]*(#.*)?$", code[line])) return(max(around))
  after <- ids[first[ids] > line]
  if (length(after)) min(after[first[after] == min(first[after])])
}

# ---- Following the code

going <- FALSE
stepping <- FALSE
# Copies of this can end up in other processes, where nobody could answer.
process <- Sys.getpid()
# With an environment, only pause there or in whatever called it.
home <- NULL
home_depth <- 0L
# What each of the functions that are underway did last. The first place is for the file itself.
now <- integer()
where <- list()
# Files that brought in others with source().
levels <- 0L

# This runs before every statement, so it has to be quick.
arrive <- compiler::cmpfun(function(id) {
  env <- parent.frame()
  depth <- if (identical(env, .GlobalEnv)) levels[[length(levels)]] else sys.parent()
  now[[depth + 1L]] <<- id
  where[[depth + 1L]] <<- env
  if (stepping || armed[[id]]) consider(id, env, depth)
})

# The same for a statement of the file itself.
reach <- function(id, env, depth) {
  now[[depth + 1L]] <<- id
  where[[depth + 1L]] <<- env
  if (stepping || armed[[id]]) consider(id, env, depth)
}

consider <- function(id, env, depth) {
  if (!going || Sys.getpid() != process) return(invisible())
  if (stepping && (home_depth < 0L || depth < home_depth || (depth == home_depth && identical(env, home)))) {
    pause("step", depth)
  } else if (armed[[id]]) {
    why <- applies(conditions[[as.character(id)]], env)
    if (!is.null(why)) pause(why, depth)
  }
  invisible()
}

applies <- function(condition, env) {
  if (is.null(condition)) return("stop")
  tryCatch(
    if (isTRUE(as.logical(eval(parse(text = condition, keep.source = FALSE), env)))) "stop",
    error = function(e) paste("unclear", strsplit(conditionMessage(e), "\n", fixed = TRUE)[[1L]][1L])
  )
}

# The functions that are underway and belong to the user, the last one first.
underway <- function(depth) {
  out <- list()
  for (k in rev(seq_len(min(depth, sys.nframe()) + 1L) - 1L)) {
    if (k + 1L > length(now) || is.na(now[k + 1L])) next
    env <- where[[k + 1L]]
    is_file <- k %in% levels
    if (!is_file && !identical(sys.frame(k), env)) next
    name <- if (is_file) "" else paste(deparse(sys.call(k)[[1L]], nlines = 1L), collapse = "")
    # What lapply calls has no name of its own.
    if (nchar(name) > 60L || startsWith(name, "function(") || startsWith(name, "(function(")) name <- "function"
    out <- c(out, list(list(id = now[k + 1L], env = env, name = name, depth = k)))
  }
  out
}

pause <- function(why, depth) {
  frames <- underway(depth)
  rows <- vapply(frames, function(f) paste(first[f$id], f$name, files[[file_of[f$id]]]$path, sep = "\t"), "")
  how <- session$pause(paste(c(gsub("[\r\n]+", " ", why), rows), collapse = "\n"), lapply(frames, function(f) f$env))
  stepping <<- how != "on"
  home <<- NULL
  home_depth <<- -1L
  if (how == "over") {
    home <<- frames[[1L]]$env
    home_depth <<- frames[[1L]]$depth
  } else if (how == "out") {
    home_depth <<- frames[[1L]]$depth
    # Nothing called the file.
    stepping <<- home_depth > 0L
  }
}

# ---- Running a file

# These take the place of the usual functions while a file is debugged.
masks <- list(
  source = function(file, local = FALSE, echo = FALSE, ..., chdir = FALSE, encoding = "UTF-8") {
    envir <- if (is.environment(local)) local else if (isTRUE(local)) parent.frame() else globalenv()
    if (!is.character(file) || length(file) != 1L || !file.exists(file)) return(base::source(file, envir, echo, ..., chdir = chdir))
    bring_in(file, envir, chdir, encoding, sys.nframe())
  },
  browser = function(text = "", condition = NULL, expr = TRUE, skipCalls = 0L) {
    env <- parent.frame()
    if (isTRUE(as.logical(expr)) && going) pause("stop", if (identical(env, globalenv())) levels[length(levels)] else sys.parent())
    invisible()
  }
)

bring_in <- function(file, envir, chdir, encoding, level) {
  path <- normalizePath(file)
  code <- readLines(path, warn = FALSE, encoding = encoding)
  expressions <- parse(text = code, keep.source = TRUE, srcfile = srcfilecopy(basename(path), code))
  marked <- Filter(function(mark) mark$same == same(path), marks)
  plan <- study(if (length(marked)) marked[[1L]]$path else session$known(path), code, expressions)
  before <- levels
  levels <<- c(levels, level)
  on.exit(levels <<- before)
  if (chdir) {
    folder <- setwd(dirname(path))
    on.exit(setwd(folder), add = TRUE)
  }
  result <- list(value = NULL, visible = FALSE)
  for (i in seq_along(plan$steps)) {
    reach(plan$ids[i], envir, level)
    result <- withVisible(eval(plan$steps[[i]], envir))
  }
  invisible(result)
}

run <- function(path, code) {
  now <<- integer(64L) + NA
  where <<- vector("list", 64L)
  levels <<- 0L
  stepping <<- FALSE
  going <<- TRUE
  on.exit({
    going <<- FALSE
    where <<- list()
  })
  attach(masks, name = "chevron:debugger", warn.conflicts = FALSE)
  on.exit(detach("chevron:debugger", character.only = TRUE), add = TRUE)
  plan <- NULL
  withCallingHandlers(
    session$run(basename(gsub("\\", "/", path, fixed = TRUE)), code, globalenv(), function(expressions) {
      plan <<- study(path, strsplit(code, "\n", fixed = TRUE)[[1L]], expressions)
      plan$steps
    }, function(i) reach(plan$ids[i], globalenv(), 0L)),
    error = function(e) {
      # Nothing else caught it. Its variables are still there to be looked at.
      if (is.null(plan)) return()
      session$failed(e)
      pause("error", sys.nframe())
      # Do not pause once more on the way out.
      going <<- FALSE
    }
  )
}

take_marks <- function(text) {
  rows <- strsplit(strsplit(text, "\n", fixed = TRUE)[[1L]], "\t", fixed = TRUE)
  marks <<- lapply(rows, function(row) {
    path <- paste(row[-(1:2)], collapse = "\t")
    list(line = as.integer(row[1L]), condition = row[2L], path = path, same = same(path))
  })
  if (going) arm()
}
