# Does one thing with the requests of an organization for Chevron, by the rules in the folder that R is started in.
#
# That folder is not part of Chevron: its R files hold the rules, its config folder the questions. Nothing
# is decided here. What to do arrives on standard input as JSON, with its name under "verb". What came of it leaves on
# standard output as JSON, in one line that starts with the character 036. Other programs can work with the same
# files, so a request is always read again right before something is written into it.

local({
  tell <- function(answer) {
    text <- as.character(jsonlite::toJSON(answer, auto_unbox = TRUE, null = "null", na = "null", digits = NA))
    writeLines(paste0("\036", enc2utf8(text)), stdout(), useBytes = TRUE)
    flush(stdout())
  }
  # Something that the user can read, and that is not a mistake in the code.
  refuse <- function(...) stop(structure(class = c("refused", "error", "condition"), list(message = paste0(...), call = NULL)))

  input <- file("stdin", "r", encoding = "UTF-8")
  asked <- readLines(input, warn = FALSE)
  close(input)

  # A model on this computer must not be asked by way of another one.
  Sys.setenv(no_proxy = "127.0.0.1,localhost,::1", NO_PROXY = "127.0.0.1,localhost,::1")

  # Whether the model is on this computer. Ollama can pass questions on to its own servers, and says so in its list.
  is_here <- function(cfg) {
    base <- llm_base_url(cfg)
    host <- sub("^[a-z]+://", "", tolower(regmatches(base, regexpr("^[a-zA-Z]+://[^/?#]*", base))))
    if (!length(host) || grepl("@", host, fixed = TRUE)) return(FALSE)
    if (!sub(":[0-9]+$", "", host) %in% c("127.0.0.1", "localhost", "[::1]")) return(FALSE)
    if (grepl("[:-]cloud$", tolower(cfg$llm_model))) return(FALSE)
    if (!identical(cfg$llm_provider, "ollama")) return(TRUE)
    listed <- tryCatch({
      answer <- httr2::req_perform(httr2::req_timeout(httr2::request(paste0(base, "/api/tags")), 2))
      httr2::resp_body_json(answer, simplifyVector = FALSE)$models
    }, error = function(e) list())
    !any(vapply(listed, function(m) identical(m$name, cfg$llm_model) && nzchar(m$remote_host %||% ""), logical(1)))
  }

  open <- function(cfg, id) {
    if (!file.exists(request_path(cfg, id))) refuse("The request is not there any more.")
    rec <- load_request(cfg, id)
    if (!narrative_intact(rec)) refuse("The words of the person who asked were changed in the file, so nothing was done.")
    rec
  }

  # The rules have one function that reads their settings from a folder. It can carry their name, such as our_config.
  settings_of <- function(folder) {
    name <- ls(globalenv(), pattern = "_config$")
    name <- name[vapply(name, exists, logical(1), envir = globalenv(), mode = "function")]
    if (length(name) != 1) refuse("The rules need exactly one function whose name ends in _config, to read their settings. They have ", length(name), ".")
    get(name, envir = globalenv(), mode = "function")(folder)
  }

  work <- function(ask) {
    cfg <- settings_of(getwd())
    org <- load_org(cfg)
    away <- isTRUE(cfg$llm_enabled) && !is_here(cfg)
    if (away) {
      cfg$llm_enabled <- FALSE
      cfg$embed_model <- ""
    }
    progress <- function(id) function(stage, label) write_progress(cfg, id, stage, label)
    # Older rules do not have everything.
    known <- function(name) exists(name, envir = globalenv(), mode = "function")

    switch(ask$verb,
      about = {
        model <- if (away) "elsewhere" else check_model(cfg)$state
        list(name = org$name, data = normalizePath(cfg$data_dir, winslash = "/", mustWork = FALSE), model = cfg$llm_model, state = model,
             checks = known("typed_example") && known("set_replaces"), roles = as.list(get0("OWNER_ROLES", envir = globalenv(), ifnotfound = character(0))),
             questions = lapply(org$questions, function(q) {
               for (k in c("options", "detail_options")) q[[k]] <- as.list(q[[k]])
               q
             }))
      },
      submit = {
        answers <- lapply(ask$answers, function(a) list(value = chr(a$value), detail = trimws(a$detail %||% "")))
        wrong <- validate_answers(org$questions, answers)
        first <- list(problem = problem_problems(ask$requester, ask$problem), wishlist = wishlist_problems(ask$wishlist))
        wrong <- lapply(c(first[lengths(first) > 0], wrong), as.list)
        if (length(wrong)) return(list(wrong = wrong))
        rec <- new_request(org, ask$requester, ask$problem, ask$wishlist, answers, classify_request(answers, org))
        if (nzchar(ask$follows %||% "")) {
          rec$follows <- ask$follows
          rec <- add_event(rec, "follows", rec$requester, ask$follows)
        }
        save_request(set_status(rec, "drafting"), cfg)
        list(id = rec$id)
      },
      draft = {
        rec <- open(cfg, ask$id)
        if (identical(rec$status, "approved")) refuse("It is approved already, so the requirements stay as they are.")
        # A second draft would throw away what somebody may be deciding about right now.
        if (identical(rec$status, "drafted")) refuse("It is drafted already.")
        if (!identical(rec$status, "drafting")) save_request(set_status(rec, "drafting"), cfg)
        draft <- run_draft(rec, org, cfg, progress(rec$id))
        # Writing them can take minutes, and somebody else may have been faster.
        rec <- open(cfg, ask$id)
        if (identical(rec$status, "drafting")) {
          rec$draft <- draft
          rec <- add_event(set_status(rec, "drafted"), "drafted", drafted_by(draft), draft$note %||% "")
          save_request(rec, cfg)
        }
        clear_progress(cfg, rec$id)
        list(id = rec$id)
      },
      review = {
        rec <- open(cfg, ask$id)
        if (length(rec$events) != ask$events) refuse("Somebody else has changed this request. Look at it again, and then decide.")
        if (nchar(trimws(ask$reviewer %||% "")) < 2) refuse("Enter your name.")
        if (same_person(ask$reviewer, rec$requester)) refuse("The person who asked for it can't review or approve it.")
        # Checks arrive as somebody typed them. What is not clear goes back with its place, and then nothing is saved.
        wrong <- list()
        for (id in names(ask$decisions)) {
          typed <- ask$decisions[[id]]$checks
          if (is.null(typed)) next
          old <- Find(function(r) identical(r$id, id), rec$draft$requirements)[["checks"]]
          read <- lapply(seq_along(typed), function(k) {
            ch <- typed[[k]]
            if (isTRUE(ch$keep)) return(Find(function(was) identical(was$id, ch$id), old))
            tryCatch({
              if (identical(ch$kind, "example")) typed_example(ch$name, ch$inputs, ch$expect, ch$tolerance, isTRUE(ch$shown), ch$id)
              else clean_check(person_check(ch$question, ch$who, ch$id))
            }, error = function(e) {
              wrong <<- c(wrong, list(list(requirement = id, check = k, why = conditionMessage(e))))
              NULL
            })
          })
          ask$decisions[[id]]$checks <- Filter(Negate(is.null), read)
        }
        if (length(wrong)) return(list(wrong = wrong))
        rec <- apply_review(rec, ask$decisions, trimws(ask$reviewer))
        if (!is.null(ask$follows)) rec <- set_follows(rec, ask$follows, trimws(ask$reviewer), cfg)
        if (!is.null(ask$replaces)) rec <- set_replaces(rec, ask$replaces, trimws(ask$reviewer), cfg)
        if (isTRUE(ask$approve)) {
          # Newer rules also look at what was agreed for earlier requests, and at the one that this follows.
          problems <- if (known("earlier_list")) approval_problems(rec, ask$reviewer, earlier_list(cfg, rec)) else approval_problems(rec, ask$reviewer)
          if (known("follow_problems")) problems <- c(problems, follow_problems(cfg, rec))
          if (length(problems)) refuse(paste(problems, collapse = " "))
          rec <- approve_request(rec, trimws(ask$reviewer), org)
        }
        save_request(rec, cfg)
        list(id = rec$id, hints = as.list(if (known("agreement_hints")) agreement_hints(rec)))
      },
      plan = {
        rec <- open(cfg, ask$id)
        if (!identical(rec$status, "approved")) refuse("The plan is written when the request is approved.")
        rec$in_progress <- "plan"
        save_request(rec, cfg)
        plan <- run_plan(rec, org, cfg, progress(rec$id))
        rec <- open(cfg, ask$id)
        if (is.null(rec[["plan"]])) {
          rec$plan <- plan
          rec$in_progress <- NULL
          save_request(add_event(rec, "plan written", plan_drafted_by(plan), plan$error %||% ""), cfg)
        }
        clear_progress(cfg, rec$id)
        list(id = rec$id)
      },
      # What was agreed for it, and for the earlier requests that it changes: files for the project of the app.
      papers = {
        rec <- open(cfg, ask$id)
        if (!identical(rec$status, "approved")) refuse("Nothing is agreed before the request is approved.")
        files <- lost <- list()
        ended <- seen <- character(0)
        while (known("has_handoff") && !is.null(rec)) {
          seen <- c(seen, rec$id)
          if (has_handoff(rec)) {
            # An example that a later request has replaced would make a test fail for ever.
            still <- rec
            still$draft$requirements <- lapply(rec$draft$requirements, function(r) {
              r$checks <- Filter(function(ch) !full_id(rec, r$id, ch$id) %in% ended, r[["checks"]] %||% list())
              r
            })
            files <- c(files, list(list(id = rec$id, file = handoff_text(rec), seal = rec$approval$handoff_sha256, tests = tests_text(still))))
          }
          ended <- c(ended, chr(rec$replaces))
          before <- rec$follows %||% ""
          rec <- NULL
          if (nzchar(before) && !before %in% seen) {
            if (file.exists(request_path(cfg, before))) rec <- open(cfg, before) else lost <- c(lost, before)
          }
          if (!identical(rec$status, "approved")) rec <- NULL
        }
        list(id = ask$id, files = files, lost = lost)
      },
      # What happened to it outside, such as that it is on a board now.
      note = {
        rec <- open(cfg, ask$id)
        save_request(add_event(rec, ask$event, ask$who, ask$detail), cfg)
        list(id = rec$id)
      },
      refuse("Nobody knows how to do this: ", ask$verb))
  }

  answer <- tryCatch({
    missing <- Filter(function(p) !requireNamespace(p, quietly = TRUE), c("jsonlite", "digest", "httr2"))
    if (length(missing)) {
      # Without jsonlite there is no other way to say it.
      cat("\036{\"error\": \"R needs these packages first: ", paste(missing, collapse = ", "), "\"}\n", sep = "")
      NULL
    } else {
      files <- list.files("R", pattern = "[.]R$", full.names = TRUE)
      if (!length(files)) refuse("There are no rules in this folder.")
      # Some may belong to an app of their own. They only need its packages once they are called.
      for (file in files) source(file, local = globalenv(), encoding = "UTF-8", keep.source = FALSE)
      work(jsonlite::fromJSON(paste(asked, collapse = "\n"), simplifyVector = FALSE))
    }
  }, error = function(e) list(error = conditionMessage(e)))
  if (!is.null(answer)) tell(answer)
})
