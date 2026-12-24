# Do heavier cars use more fuel?

cars <- mtcars[order(-mtcars$mpg), c("mpg", "wt", "cyl")]
head(cars, 4)

fit <- lm(mpg ~ wt, data = cars)
round(coef(fit), 2)

plot(cars$wt, cars$mpg, pch = 19, col = "#0066cc", las = 1, bty = "l",
     xlab = "Weight (1000 lb)", ylab = "Miles per gallon")
abline(fit, col = "#f08a24", lwd = 2)

mean(cars$price)
stop("no such column")
