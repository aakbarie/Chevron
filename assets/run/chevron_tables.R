# Describes the variables of an R session, and shows parts of tables. It never changes anything.
#
# Belongs to chevron_session.R, which loads it when Chevron asks for the first time. What it finds goes to
# Chevron's window only.

MOST_COLUMNS <- 300L
EMPTY <- "\x1f"

cell <- function(x) {
  x <- gsub("\\", "\\\\", enc2utf8(as.character(x)), fixed = TRUE)
  x <- gsub("\t", "\\t", x, fixed = TRUE)
  x <- gsub("\r", "\\r", x, fixed = TRUE)
  gsub("\n", "\\n", x, fixed = TRUE)
}

many <- function(n) formatC(n, format = "d", big.mark = ",")

# The values of a column the way a table shows them.
shown <- function(x) {
  if (!is.null(dim(x))) return(rep("…", NROW(x)))
  if (inherits(x, "sfc")) return(vapply(unclass(x), place, "", USE.NAMES = FALSE))
  if (is.list(x)) {
    return(vapply(x, function(v) {
      if (is.null(v)) EMPTY else if (is.atomic(v) && length(v) == 1L) shown(v) else paste0(class(v)[1L], " of ", length(v))
    }, ""))
  }
  gone <- is.na(x)
  out <- if (is.factor(x) || is.character(x) || is.logical(x) || (is.integer(x) && !is.object(x))) {
    as.character(x)
  } else if (is.numeric(x) && !is.object(x)) {
    trimws(formatC(x, digits = 10, format = "g"))
  } else {
    trimws(format(x))
  }
  out <- substr(enc2utf8(out), 1L, 200L)
  # Not a number is a value of its own.
  out[gone & !(if (is.numeric(x)) is.nan(x) else FALSE)] <- EMPTY
  out
}

# Where something is, in few words. All of its corners would fill the screen.
place <- function(x) {
  kind <- class(x)[2L]
  if (kind == "POINT") {
    at <- unclass(x)[1:2]
    return(if (anyNA(at)) EMPTY else paste(trimws(formatC(at, digits = 9, format = "g")), collapse = ", "))
  }
  corners <- function(v) if (is.list(v)) sum(vapply(v, corners, 0)) else if (is.matrix(v)) nrow(v) else 1
  count <- corners(unclass(x))
  words <- c(MULTIPOINT = "Points", LINESTRING = "Line", MULTILINESTRING = "Lines", POLYGON = "Area", MULTIPOLYGON = "Areas")
  if (count == 0) EMPTY else paste0(if (kind %in% names(words)) words[[kind]] else "Shape", ", ", many(count), " points")
}

is_table <- function(x) is.data.frame(x) || (is.matrix(x) && (is.atomic(x) || is.list(x)))

# The columns of anything that has rows, as a plain list.
columns_of <- function(x) {
  labels <- NULL
  if (is.data.frame(x)) {
    if (.row_names_info(x) > 0L) labels <- row.names(x)
    all <- length(x)
    x <- unclass(x)
    parts <- lapply(seq_len(min(all, MOST_COLUMNS)), function(j) x[[j]])
    titles <- names(x)[seq_along(parts)]
  } else if (is.matrix(x)) {
    labels <- rownames(x)
    all <- ncol(x)
    parts <- lapply(seq_len(min(all, MOST_COLUMNS)), function(j) x[, j])
    titles <- if (is.null(colnames(x))) paste0("[,", seq_along(parts), "]") else colnames(x)[seq_along(parts)]
  } else {
    labels <- names(x)
    all <- 1L
    parts <- list(unname(x))
    titles <- "value"
  }
  if (!is.null(labels)) {
    parts <- c(list(labels), parts)
    titles <- c("name", titles)
    all <- all + 1L
  }
  count <- if (length(parts)) NROW(parts[[1L]]) else 0L
  list(parts = parts, titles = as.character(titles), all = all, count = count)
}

kind_of <- function(x) {
  kind <- if (is.object(x)) class(x)[1L] else typeof(x)
  if (kind == "double") "number" else kind
}
is_number <- function(x) is.numeric(x) && !is.factor(x) && is.null(dim(x))

brief <- function(x) {
  first <- if (is.object(x)) format(utils::head(x, 5L)) else utils::head(x, 5L)
  text <- if (is.character(x)) encodeString(substr(first, 1L, 60L), quote = "\"") else if (is.object(x)) as.character(first) else shown(first)
  text[text == EMPTY] <- "NA"
  paste0(paste(trimws(text), collapse = ", "), if (length(x) > 5L) ", …" else "")
}

describe <- function(x) {
  size <- preview <- ""
  columns <- character()
  sort <- "value"
  kind <- class(x)[1L]
  if (is.function(x)) {
    sort <- "function"
    given <- names(formals(args(x)))
    preview <- paste0("(", paste(given, collapse = ", "), ")")
  } else if (is_table(x)) {
    sort <- "table"
    size <- paste(many(nrow(x)), "×", many(ncol(x)))
    columns <- if (is.data.frame(x)) names(x) else colnames(x)
    columns <- utils::head(as.character(columns), MOST_COLUMNS)
    preview <- paste(utils::head(columns, 12L), collapse = ", ")
  } else if (is.atomic(x) && !is.null(x) && is.null(dim(x))) {
    if (length(x) != 1L) {
      sort <- "values"
      size <- many(length(x))
    }
    if (!is.object(x)) kind <- kind_of(x)
    preview <- brief(x)
  } else if (is.list(x) && !is.object(x)) {
    size <- many(length(x))
    preview <- if (is.null(names(x))) "" else paste(utils::head(names(x), 12L), collapse = ", ")
    columns <- utils::head(names(x), MOST_COLUMNS)
  }
  list(sort, kind, size, preview, columns)
}

# The arguments of a function that nothing has used yet. Looking at one would evaluate it.
untouched <- function(env) {
  lines <- utils::capture.output(.Internal(inspect(env, 2L, 0L)))
  tags <- grep("^ *\t*TAG: .* SYMSXP .*\"", lines)
  waits <- tags[grepl(" PROMSXP ", lines[tags + 1L], fixed = TRUE) & !grepl("[[,]VAL[],]", lines[tags + 1L])]
  sub("^[^\"]*\"(.*)\"[^\"]*$", "\\1", lines[waits])
}
# How R tells that differs between versions, so try it once.
can_tell <- NULL
waiting <- function(env) {
  if (identical(env, globalenv())) return(character())
  if (is.null(can_tell)) {
    can_tell <<- tryCatch((function(used, not) {
      force(used)
      identical(untouched(environment()), "not")
    })(1 + 1, stop("never")), error = function(e) FALSE)
  }
  if (can_tell) return(untouched(env))
  # Otherwise anything that is more than a name could do something.
  maybe <- names(Filter(is.call, as.list(sys.function(which(vapply(sys.frames(), identical, NA, env))[1L]))))
  setdiff(maybe, "")
}

names_now <- function(env) {
  waits <- tryCatch(waiting(env), error = function(e) character())
  lines <- vapply(ls(env, sorted = FALSE), function(name) {
    about <- list("value", "", "", "", character())
    map <- FALSE
    # Reading one of these would run code.
    if (bindingIsActive(name, env)) {
      about[[2L]] <- "active binding"
    } else if (name %in% waits) {
      about[[2L]] <- "not used yet"
    } else if (eval(call("missing", as.name(name)), env)) {
      about[[2L]] <- "not given"
    } else {
      # Even getting it can fail, and the others have to appear all the same.
      about <- tryCatch({
        value <- get(name, env, inherits = FALSE)
        map <- tryCatch(is.data.frame(value) && session$part("chevron_maps.R")$can_map(value), error = function(e) FALSE)
        describe(value)
      }, error = function(e) about)
    }
    fields <- c(about[[1L]], name, about[[2L]], about[[3L]], substr(paste(about[[4L]], collapse = " "), 1L, 200L), paste(about[[5L]], collapse = "\x1f"), if (map) "map" else "")
    paste(cell(fields), collapse = "\t")
  }, "")
  paste(lines, collapse = "\n")
}

# The table on show, so that going on in it does not sort it again.
looking <- list()

look_at <- function(env, name, by = 0L, down = FALSE, holding = "") {
  # What a function does not have itself, it may find in the session.
  if (!exists(name, env, inherits = FALSE)) env <- globalenv()
  if (!exists(name, env, inherits = FALSE)) stop("It is not there any more.", call. = FALSE)
  value <- get(name, env, inherits = FALSE)
  if (is.null(looking$view) || !identical(looking$name, name) || !identical(looking$value, value)) {
    if (!is_table(value) && !(is.atomic(value) && !is.null(value))) stop("This is not a table any more.", call. = FALSE)
    looking <<- list(name = name, value = value, view = columns_of(value), key = NULL)
  }
  key <- list(by, down, holding)
  if (!identical(looking$key, key)) {
    parts <- looking$view$parts
    rows <- seq_len(looking$view$count)
    if (by > 0L && !is.list(parts[[by]]) && is.null(dim(parts[[by]]))) rows <- order(parts[[by]], decreasing = down, na.last = TRUE)
    if (nzchar(holding)) {
      keep <- logical(looking$view$count)
      for (part in parts) {
        text <- if (is.numeric(part) && !is.object(part)) as.character(part) else shown(part)
        keep <- keep | (!is.na(text) & grepl(tolower(holding), tolower(text), fixed = TRUE))
      }
      rows <- rows[keep[rows]]
    }
    looking$rows <<- rows
    looking$key <<- key
  }
  looking
}

table_part <- function(env, name, asked) {
  now <- look_at(env, name, as.integer(asked[4L]) + 1L, asked[5L] == "1", paste(asked[-(1:5)], collapse = "\n"))
  start <- as.integer(asked[2L])
  rows <- now$rows[seq_along(now$rows) > start & seq_along(now$rows) <= start + as.integer(asked[3L])]
  view <- now$view
  titles <- c(
    paste(asked[1L], start, length(now$rows), view$count, view$all, sep = "\t"),
    paste(cell(view$titles), collapse = "\t"),
    paste(vapply(view$parts, function(p) paste0(if (is_number(p)) "#" else "", cell(kind_of(p))), ""), collapse = "\t")
  )
  if (!length(rows) || !length(view$parts)) return(paste(titles, collapse = "\n"))
  cells <- lapply(view$parts, function(p) cell(shown(if (is.null(dim(p))) p[rows] else p[rows, , drop = FALSE])))
  paste(c(titles, do.call(paste, c(cells, sep = "\t"))), collapse = "\n")
}

about_column <- function(env, name, asked) {
  part <- look_at(env, name)$view$parts[[as.integer(asked[2L]) + 1L]]
  missing <- if (is.list(part)) sum(vapply(part, is.null, NA)) else sum(is.na(part))
  facts <- if (is_number(part)) {
    known <- part[!is.na(part)]
    if (length(known)) paste0(c("Smallest", "Mean", "Median", "Largest"), ": ", c(shown(min(known)), shown(mean(known)), shown(stats::median(known)), shown(max(known))))
  } else if (is.atomic(part) && is.null(dim(part))) {
    # Counting whole numbers is much faster than counting words.
    known <- if (is.factor(part)) droplevels(part) else factor(shown(part[!is.na(part)]))
    counts <- sort(table(known), decreasing = TRUE)
    c(paste(many(length(counts)), "different values"), if (length(counts)) paste0(names(utils::head(counts, 6L)), ": ", many(as.integer(utils::head(counts, 6L)))))
  }
  paste(c(asked[1:2], cell_lines(facts), paste("Missing:", many(missing))), collapse = "\n")
}
cell_lines <- function(x) if (length(x)) gsub("[\r\n]+", " ", x)

look <- function(kind, name, asked, env, tell) {
  asked <- strsplit(paste0(asked, "\n"), "\n", fixed = TRUE)[[1L]]
  tryCatch(
    suppressWarnings(suppressMessages(switch(kind,
      names = tell("names", names_now(env)),
      table = tell("table", table_part(env, name, c(asked, rep("", max(0L, 6L - length(asked)))))),
      about = tell("about", about_column(env, name, asked))
    ))),
    error = function(e) tell("nothing", paste0(asked[1L], "\n", conditionMessage(e)))
  )
}

forget <- function() looking <<- list()
