# Puts the language server for R, and the packages that check and tidy code, into a folder of its own.
# Chevron runs this once, after a click on Install.

folder <- commandArgs(trailingOnly = TRUE)
dir.create(folder, recursive = TRUE, showWarnings = FALSE)
# Everything it needs comes along, so that it never depends on the packages of a project.
.libPaths(folder, include.site = FALSE)

# A mirror that was chosen for this computer counts. Otherwise it is the usual one.
repos <- getOption("repos")
if (length(repos) == 0L || repos[[1L]] %in% c("@CRAN@", "")) repos <- c(CRAN = "https://cloud.r-project.org")
options(install.packages.check.source = "no")

wanted <- c("languageserver", "lintr", "styler")
install.packages(wanted, lib = folder, repos = repos)
missing <- wanted[!dir.exists(file.path(folder, wanted))]
if (length(missing) > 0L) stop("could not install ", paste(missing, collapse = ", "))
