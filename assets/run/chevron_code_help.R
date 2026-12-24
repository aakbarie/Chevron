# Starts the language server that tells Chevron about R code: names, mistakes and explanations.
# It is started by Chevron, answers on standard output, and ends together with Chevron.

folder <- commandArgs(trailingOnly = TRUE)
# The server can be in a folder of its own, so that the packages of the project stay as they are.
if (length(folder) == 1L) .libPaths(c(folder, .libPaths()))

languageserver::run()
