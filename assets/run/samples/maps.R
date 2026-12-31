# Makes the maps that tests and pictures show, on an island that does not exist, and records what
# chevron_maps.R says about them. Run it in this folder after a change there: Rscript --vanilla maps.R

library(sf)
sf_use_s2(FALSE)
set.seed(11)

# An island in the open sea, in kilometres around its middle.
turn <- seq(0, 2 * pi, length.out = 181)[-181]
coast <- 30 + 5 * sin(2 * turn + 1) + 3.5 * sin(3 * turn) + 1.6 * sin(7 * turn + 2) + rnorm(180, 0, 0.35)
coast <- cbind(1.45 * coast * cos(turn), coast * sin(turn))
island <- st_sfc(st_polygon(list(rbind(coast, coast[1, ]))))

# Many small pieces, each of which goes to the nearest of a few towns. That gives borders like those of old counties.
towns <- st_coordinates(st_sample(island, 19, type = "hexagonal"))
pieces <- st_collection_extract(st_voronoi(st_combine(st_sample(island, 2600)), island))
pieces <- st_intersection(pieces, island)
middle <- st_coordinates(st_centroid(pieces))
near <- apply(middle, 1, function(p) which.min((towns[, 1] - p[1])^2 + (towns[, 2] - p[2])^2))
names_for <- c("Alder", "Birch Bay", "Cedar", "Dunmore", "Eastfield", "Fairhaven", "Glen", "Harbor", "Ivy Hill", "Juniper", "Kingsley", "Lakeside", "Marsh End", "Northgate", "Oakdale", "Pinewood", "Quarry", "Ridge", "Southport", "Thornbury", "Upland")
shapes <- do.call(c, lapply(sort(unique(near)), function(i) st_union(pieces[near == i])))
shapes <- st_simplify(shapes, dTolerance = 0)
count <- length(shapes)
size <- as.numeric(st_area(shapes))
people <- round(size * exp(rnorm(count, 4.1, 0.75)), -2)

here <- "+proj=laea +lat_0=30 +lon_0=-141 +units=km +ellps=WGS84"
districts <- st_sf(district = names_for[seq_len(count)], people = people, geometry = st_set_crs(shapes, here))
districts <- st_transform(districts, 32607)

inside <- st_sample(island, 30)
at <- rbind(st_coordinates(inside), c(-49, -22), c(47, 25))
clinics <- data.frame(clinic = paste("Clinic", seq_len(nrow(at))), beds = round(exp(rnorm(nrow(at), 3.6, 0.6))), kind = sample(c("Public", "Private", "Church"), nrow(at), TRUE, c(0.6, 0.25, 0.15)))
clinics$beds[7] <- NA
clinics <- st_transform(st_sf(clinics, geometry = st_sfc(lapply(seq_len(nrow(at)), function(i) st_point(at[i, ])), crs = here)), 4326)

# Somebody took latitude for longitude here, which happens often and gives no error.
homes <- st_coordinates(st_transform(st_sfc(lapply(seq_len(24), function(i) st_point(st_coordinates(st_sample(island, 1)))), crs = here), 4326))
visits <- st_as_sf(data.frame(week = sample(1:6, 24, TRUE), lat = homes[, "Y"], lon = homes[, "X"]), coords = c("lat", "lon"), crs = 4326)

sf_use_s2(TRUE)
maps <- new.env()
sys.source("../chevron_maps.R", envir = maps)
maps$edition <- 0L
answers <- character()
ask <- function(kind, name, asked) maps$look(kind, name, paste(c("0", "variable", asked), collapse = "\n"), globalenv(), function(kind, text) {
  if (kind == "map") {
    file <- strsplit(text, "\t", fixed = TRUE)[[1]][4]
    file.copy(file, paste0(name, ".wkb"), overwrite = TRUE)
    text <- sub(file, "FILE", text, fixed = TRUE)
  }
  text <- gsub("\n", "\\n", gsub("\t", "\\t", gsub("\\", "\\\\", text, fixed = TRUE), fixed = TRUE), fixed = TRUE)
  answers <<- c(answers, paste(kind, name, if (kind == "map") "" else asked, text, sep = "\t"))
})
for (name in c("districts", "clinics", "visits")) {
  ask("map", name, "0")
  for (column in setdiff(names(get(name)), "geometry")) ask("values", name, column)
}
writeLines(answers, "maps.txt", useBytes = TRUE)
