# The science comes first, and it happens here. The core in Rust has to agree with what this finds.
# Paths start at the project's folder.

weeks <- read.csv("research/example.csv")
weeks$group <- factor(weeks$group, levels = c("unchanged", "changed"))
weeks$period <- factor(weeks$period, levels = c("before", "after"))

# Difference in differences: the last term is what the change added.
fit <- lm(visits ~ group * period, data = weeks)
print(summary(fit))

effect <- "groupchanged:periodafter"
found <- lapply(c(0.90, 0.95, 0.99), function(level) {
  interval <- confint(fit, effect, level = level)
  data.frame(
    level = level,
    effect = coef(fit)[[effect]],
    standard_error = summary(fit)$coefficients[effect, "Std. Error"],
    low = interval[1],
    high = interval[2]
  )
})

# These numbers are what `cargo test` compares the core with.
write.csv(do.call(rbind, found), "core/tests/from_r.csv", row.names = FALSE, quote = FALSE)
