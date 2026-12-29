# Reads maps for Chevron, and looks for mistakes that R itself does not mention. It never changes anything.
#
# Belongs to chevron_session.R, which loads it when Chevron asks for the first time. A layer is a variable or a
# file. Its shapes go into a temporary file, as well-known binary in longitude and latitude, one after the other.
# What it finds goes to Chevron's window only.

# How many shapes are drawn. Of more than that, some are left out evenly.
MOST_SHAPES <- 100000L
# Looking for broken borders takes too long beyond this many bytes, which is about a million corners.
MOST_TO_CHECK <- 16e6
# How many places to look at where a few tell enough.
SOME <- 2000L

cell <- function(x) {
  x <- gsub("\\", "\\\\", enc2utf8(as.character(x)), fixed = TRUE)
  x <- gsub("\t", "\\t", x, fixed = TRUE)
  x <- gsub("\r", "\\r", x, fixed = TRUE)
  gsub("\n", "\\n", x, fixed = TRUE)
}
line <- function(...) paste(cell(c(...)), collapse = "\t")
many <- function(n) formatC(n, format = "d", big.mark = ",")
counted <- function(n, one, more = paste0(one, "s")) paste(many(n), if (n == 1L) one else more)

# The layers that were read so far, so that nothing is read or checked twice.
layers <- list()

# ---- Where a layer comes from

# The columns of an ordinary table that say where something is.
places_in <- function(x) {
  if (!is.data.frame(x)) return(NULL)
  find <- function(names_for) {
    at <- which(tolower(names(x)) %in% names_for & vapply(x, is.numeric, NA))
    if (length(at)) names(x)[at[1L]]
  }
  lon <- find(c("lon", "lng", "long", "longitude"))
  lat <- find(c("lat", "latitude"))
  if (!is.null(lon) && !is.null(lat)) c(lon, lat)
}

can_map <- function(x) inherits(x, "sf") || !is.null(places_in(x))

# The files that belong together under one name.
stamp_of <- function(path) {
  beside <- paste0(sub("\\.[^.]*$", "", path), c(".shp", ".shx", ".dbf", ".prj", ".cpg"))
  files <- unique(c(path, if (grepl("\\.shp$", path, ignore.case = TRUE)) beside))
  paste(file.mtime(files), file.size(files), collapse = " ")
}

name_for <- function(path) make.names(sub("\\.[^.]*$", "", basename(path)))

read_file <- function(path) {
  if (!file.exists(path)) stop("The file is not there any more.", call. = FALSE)
  within <- tryCatch(sf::st_layers(path), error = function(e) NULL)
  if (is.null(within)) {
    stop(if (grepl("\\.shp$", path, ignore.case = TRUE)) "This shapefile cannot be read. The files that end with .shx and .dbf have to be beside it." else "This file cannot be read as a map.", call. = FALSE)
  }
  with_shapes <- which(!vapply(within$geomtype, function(g) all(is.na(g)), NA))
  if (!length(with_shapes)) stop("There are no places in this file.", call. = FALSE)
  chosen <- within$name[with_shapes[1L]]
  list(value = sf::st_read(path, layer = chosen, quiet = TRUE), layer = if (length(within$name) > 1L) chosen, others = setdiff(within$name, chosen))
}

# ---- What can be wrong with it

FINDINGS <- NULL
find <- function(level, say, code = "") FINDINGS <<- c(FINDINGS, line(level, say, code))

first_point <- function(shape) {
  while (is.list(shape)) {
    if (!length(shape)) return(c(NA_real_, NA_real_))
    shape <- shape[[1L]]
  }
  if (is.matrix(shape)) {
    if (nrow(shape)) shape[1L, 1:2] else c(NA_real_, NA_real_)
  } else {
    unclass(shape)[1:2]
  }
}

unit_of <- function(crs) {
  unit <- crs$units_gdal
  if (is.null(unit) || is.na(unit)) return("")
  known <- c(degree = "degrees", metre = "meters", meter = "meters", kilometre = "kilometers", foot = "feet", "US survey foot" = "US survey feet", "Foot_US" = "US survey feet")
  if (unit %in% names(known)) known[[unit]] else unit
}

# The part of the Earth that a system is made for: its name, and south, west, north and east.
made_for <- function(crs) {
  wkt <- crs$wkt
  box <- regmatches(wkt, regexpr("BBOX\\[[^]]*\\]", wkt))
  if (!length(box)) return(NULL)
  box <- as.numeric(strsplit(gsub("BBOX\\[|\\]", "", box), ",")[[1L]])
  name <- regmatches(wkt, regexpr("AREA\\[\"[^\"]*\"\\]", wkt))
  if (length(box) == 4L && !anyNA(box)) list(name = if (length(name)) sub("\\.( .*)?$", "", gsub("AREA\\[\"|\"\\]", "", name)) else "", box = box)
}

outside <- function(points, box) {
  # Border regions are still fine.
  spare_y <- max(1, (box[3L] - box[1L]) * 0.15)
  width <- if (box[4L] >= box[2L]) box[4L] - box[2L] else box[4L] - box[2L] + 360
  spare_x <- max(1, width * 0.15)
  east <- (points[, 1L] - (box[2L] - spare_x)) %% 360
  points[, 2L] < box[1L] - spare_y | points[, 2L] > box[3L] + spare_y | (width + 2 * spare_x < 360 & east > width + 2 * spare_x)
}

# How much larger an area comes out in this system than it is, in the middle of the layer.
stretched <- function(shapes, crs) {
  box <- sf::st_bbox(shapes)
  if (anyNA(box) || any(!is.finite(box))) return(NA_real_)
  middle <- c((box[["xmin"]] + box[["xmax"]]) / 2, (box[["ymin"]] + box[["ymax"]]) / 2)
  half <- max(box[["xmax"]] - box[["xmin"]], box[["ymax"]] - box[["ymin"]], 1) / 2000
  at <- function(x, y) middle + c(x, y) * half
  square <- sf::st_sfc(sf::st_polygon(list(rbind(at(-1, -1), at(1, -1), at(1, 1), at(-1, 1), at(-1, -1)))), crs = crs)
  before <- sf::sf_use_s2(TRUE)
  on.exit(sf::sf_use_s2(before))
  flat <- as.numeric(units::set_units(sf::st_area(square), "m^2", mode = "standard"))
  true <- as.numeric(units::set_units(sf::st_area(sf::st_transform(square, 4326)), "m^2", mode = "standard"))
  if (is.finite(flat) && is.finite(true) && true > 0) flat / true else NA_real_
}

check <- function(x, shapes, binary, crs, is_file, path, name, first_line, lost) {
  # What to run, starting with the file if it is not a variable yet.
  code <- function(...) paste(c(first_line, ...), collapse = "\n")
  all <- length(shapes)
  empty <- sum(sf::st_is_empty(shapes)) - lost
  if (empty > 0L) find("look", paste(if (empty == 1L) "One row has" else paste(many(empty), "rows have"), "no place. It is easy to lose them on the way: a map leaves them out, and so does a match with another layer."))
  there <- shapes[!sf::st_is_empty(shapes)]
  if (!length(there)) return("none")
  some <- there[unique(round(seq(1, length(there), length.out = min(length(there), SOME))))]
  points <- t(vapply(some, first_point, numeric(2L)))
  box <- sf::st_bbox(there)
  widest <- suppressWarnings(max(abs(box[c("xmin", "xmax")])))
  highest <- suppressWarnings(max(abs(box[c("ymin", "ymax")])))
  like_degrees <- is.finite(widest) && is.finite(highest) && widest <= 180 && highest <= 90
  turned <- is.finite(widest) && is.finite(highest) && widest <= 90 && highest > 90 && highest <= 180
  turn_back <- sprintf("sf::st_geometry(%1$s) <- sf::st_sfc(sf::st_geometry(%1$s) * matrix(c(0, 1, 1, 0), 2), crs = 4326)", name)
  how <- "known"
  if (is.na(crs)) {
    lost <- if (is_file && grepl("\\.shp$", path, ignore.case = TRUE)) " A shapefile says so in a file that ends with .prj, which is missing here." else ""
    if (like_degrees) {
      find("wrong", paste0("Nothing says which coordinate system its numbers are in.", lost, " They look like longitude and latitude, so Chevron shows them as that. Make sure, then say so in your code."), code(sprintf("%1$s <- sf::st_set_crs(%1$s, 4326)", name)))
      how <- "guessed"
    } else if (turned) {
      find("wrong", "Nothing says which coordinate system its numbers are in. They look like latitude and longitude, in the wrong order: longitude has to come first.", code(turn_back))
      return("nowhere")
    } else {
      find("wrong", paste0("Nothing says which coordinate system its numbers are in, so nobody can tell where on Earth this is.", lost, " Ask whoever made it, and do not guess."))
      how <- "flat"
    }
  } else if (sf::st_is_longlat(crs)) {
    if (turned) {
      find("wrong", "Latitude and longitude are swapped. Longitude has to come first, also in st_as_sf(coords = …).", code(turn_back))
      return("nowhere")
    }
    if (!like_degrees) {
      odd <- sum(abs(points[, 1L]) > 180 | abs(points[, 2L]) > 90, na.rm = TRUE)
      find("wrong", paste0("It says that its numbers are degrees, but ", if (odd == nrow(points)) "they are" else "some are", " too large for that. They probably belong to another coordinate system."))
      return("nowhere")
    }
    if (all(sf::st_dimension(some) == 0L, na.rm = TRUE)) {
      at <- if (length(there) <= MOST_SHAPES) t(vapply(there, first_point, numeric(2L))) else points
      zero <- sum(abs(at[, 1L]) < 1e-6 & abs(at[, 2L]) < 1e-6, na.rm = TRUE)
      if (zero > 0L) find("wrong", paste0(if (zero == 1L) "One place is" else paste(many(zero), "places are"), " at 0, 0, which is in the sea off Africa. That usually stands for an address that was not found."))
    }
  } else if (like_degrees && !identical(unit_of(crs), "degrees")) {
    find("wrong", paste0("Its numbers look like longitude and latitude, but it says that they are ", unit_of(crs), ". R does not notice. Every distance and every match with another layer will be wrong."), code(sprintf("sf::st_crs(%s) <- NA", name), sprintf("sf::st_crs(%s) <- 4326", name)))
    how <- "doubted"
  }
  if (how == "known") {
    area <- made_for(crs)
    if (!is.null(area)) {
      earth <- tryCatch(sf::st_coordinates(sf::st_transform(sf::st_sfc(lapply(seq_len(nrow(points)), function(i) sf::st_point(points[i, ])), crs = crs), "OGC:CRS84")), error = function(e) NULL)
      earth <- if (!is.null(earth)) earth[is.finite(earth[, 1L]) & is.finite(earth[, 2L]), 1:2, drop = FALSE]
      if (NROW(earth)) {
        out <- outside(earth, area$box)
        if (mean(out) > 0.02) {
          find(if (mean(out) > 0.5) "wrong" else "look", paste0("Its coordinate system is made for this area only: ", area$name, ". ", if (all(out)) "All of it is" else "Part of it is", " outside. Either the system is the wrong one, or distances and areas are off there."))
        }
      }
    }
    if (!sf::st_is_longlat(crs)) {
      times <- tryCatch(stretched(there, crs), error = function(e) NA_real_)
      if (is.finite(times) && abs(times - 1) > 0.03) {
        find("look", paste0("Areas measured in this coordinate system come out ", round(abs(times - 1) * 100), "% too ", if (times > 1) "large" else "small", " here, and distances are off as well. Measure in longitude and latitude instead, which R does on the globe."), code(sprintf("sf::st_area(sf::st_transform(%s, 4326))", name)))
      }
    }
  }
  if (length(binary) && sum(lengths(binary)) <= MOST_TO_CHECK && any(sf::st_dimension(some) == 2L, na.rm = TRUE)) {
    # On the flat map, as the borders were drawn.
    bad <- sum(!sf::st_is_valid(sf::st_set_crs(shapes, NA)), na.rm = TRUE)
    if (bad > 0L) find("wrong", paste0(if (bad == 1L) "One shape has a border that crosses or touches itself. Its area" else paste(many(bad), "shapes have borders that cross or touch themselves. Their areas"), " can come out as nothing, and matches with other layers can miss ", if (bad == 1L) "it." else "them."), code(sprintf("%1$s <- sf::st_make_valid(%1$s)", name)))
  } else if (sum(lengths(binary)) > MOST_TO_CHECK) {
    find("note", "It is too large to look for broken borders here.", code(sprintf("table(sf::st_is_valid(%s))", name)))
  }
  if (all(sf::st_dimension(some) > 0L, na.rm = TRUE)) {
    same <- sum(duplicated(binary[lengths(binary) > 9L]))
    if (same > 0L) {
      find("look", paste0("There are ", counted(all - empty - lost, "row"), ", but only ", counted(all - empty - lost - same, "different shape"), ". That happens when one shape matches several rows of another table. Adding up a column then counts some shapes more than once."), code(sprintf("%1$s[!duplicated(sf::st_geometry(%1$s)), ]", name)))
    }
  }
  if (is_file && grepl("\\.shp$", path, ignore.case = TRUE)) {
    short <- names(x)[nchar(names(x)) == 10L]
    if (length(short)) find("look", paste0("Shapefiles cut the names of columns to ten characters. This may have happened here: ", paste(utils::head(short, 5L), collapse = ", "), "."))
  }
  how
}

# ---- Reading a layer

# Heights are left out. Curved lines are drawn with many short ones, and curved areas not at all, as sf cannot do that.
plain <- function(shapes) {
  if (!is.null(attr(shapes, "z_range")) || !is.null(attr(shapes, "m_range"))) shapes <- sf::st_zm(shapes)
  kinds <- as.character(sf::st_geometry_type(shapes))
  odd <- !kinds %in% c("POINT", "LINESTRING", "POLYGON", "MULTIPOINT", "MULTILINESTRING", "MULTIPOLYGON", "GEOMETRYCOLLECTION")
  if (!any(odd)) return(shapes)
  shapes[odd] <- lapply(shapes[odd], function(shape) {
    made <- tryCatch(sf::st_cast(sf::st_sfc(shape), "LINESTRING")[[1L]], error = function(e) NULL)
    if (is.null(made)) sf::st_geometrycollection() else made
  })
  lost <- sum(sf::st_is_empty(shapes[odd]))
  if (lost > 0L) find("note", if (lost == 1L) "One shape has curved borders. It is not shown or checked here." else paste(many(lost), "shapes have curved borders. They are not shown or checked here."))
  attr(shapes, "lost") <- lost
  shapes
}

take_in <- function(env, from, name) {
  if (from == "file") {
    stamp <- stamp_of(name)
    known <- layers[[paste("file", name)]]
    if (!is.null(known) && identical(known$stamp, stamp)) return(known)
    got <- read_file(name)
    value <- got$value
  } else {
    if (!exists(name, env, inherits = FALSE)) env <- globalenv()
    if (!exists(name, env, inherits = FALSE)) stop("It is not there any more.", call. = FALSE)
    value <- get(name, env, inherits = FALSE)
    known <- layers[[paste("variable", name)]]
    if (!is.null(known) && identical(known$stamp, value)) return(known)
    if (!can_map(value)) stop("There are no places in it any more.", call. = FALSE)
    stamp <- value
    got <- NULL
  }
  FINDINGS <<- NULL
  is_file <- from == "file"
  short <- if (is_file) name_for(name) else name
  shown_path <- if (is_file) sub(paste0(getwd(), "/"), "", normalizePath(name, "/"), fixed = TRUE)
  first_line <- if (is_file) sprintf("%s <- sf::st_read(%s%s)", short, encodeString(shown_path, quote = "\""), if (is.null(got$layer)) "" else paste0(", layer = ", encodeString(got$layer, quote = "\"")))
  # A name that is not a word on its own needs quotes in code.
  if (!is_file && make.names(short) != short) short <- paste0("`", short, "`")
  if (length(got$others)) find("note", paste0("This file has ", length(got$others) + 1L, " layers. You see ", got$layer, ". The others are ", paste(utils::head(got$others, 8L), collapse = ", "), if (length(got$others) > 8L) ", …", "."))
  if (!inherits(value, "sf")) {
    from_columns <- places_in(value)
    find("note", paste0("Taken from the columns ", from_columns[1L], " and ", from_columns[2L], ", as longitude and latitude. To calculate with it, make it a map first."), sprintf("%1$s <- sf::st_as_sf(%1$s, coords = c(%2$s, %3$s), crs = 4326, na.fail = FALSE)", short, encodeString(from_columns[1L], quote = "\""), encodeString(from_columns[2L], quote = "\"")))
    value <- sf::st_as_sf(as.data.frame(value), coords = from_columns, crs = 4326, remove = FALSE, na.fail = FALSE)
  }
  crs <- sf::st_crs(value)
  shapes <- plain(sf::st_geometry(value))
  lost <- attr(shapes, "lost")
  binary <- unclass(sf::st_as_binary(shapes))
  attributes(binary) <- NULL
  how <- check(value, shapes, binary, crs, is_file, name, short, first_line, if (is.null(lost)) 0L else lost)
  rows <- seq_along(shapes)
  if (length(rows) > MOST_SHAPES) rows <- unique(round(seq(1, length(rows), length.out = MOST_SHAPES)))
  if (how %in% c("known", "doubted") && !(sf::st_is_longlat(crs) && isTRUE(crs == sf::st_crs("OGC:CRS84")))) {
    binary <- unclass(sf::st_as_binary(sf::st_transform(shapes[rows], "OGC:CRS84")))
    attributes(binary) <- NULL
  } else {
    binary <- binary[rows]
  }
  dimension <- sf::st_dimension(shapes)
  dimension <- dimension[!is.na(dimension)]
  kind <- if (!length(dimension)) "nothing" else c("points", "lines", "areas")[max(dimension) + 1L]
  edition <<- edition + 1L
  layer <- list(stamp = stamp, value = sf::st_drop_geometry(value), rows = rows, binary = binary, how = how, kind = kind, all = length(shapes), crs = crs, findings = FINDINGS, edition = edition)
  layers[[paste(from, name)]] <<- layer
  # The ones that nobody has asked for in a while are read again if they are needed.
  if (length(layers) > 12L) layers <<- layers[-1L]
  layer
}
# Another number to begin with in each session, so that nobody takes a layer for one from the session before.
edition <- as.integer(as.numeric(Sys.time()) %% 2e6) * 1000L

is_number <- function(x) is.numeric(x) && !is.factor(x) && is.null(dim(x)) || inherits(x, "units")
columns_of <- function(x) Filter(function(name) is.atomic(x[[name]]) && is.null(dim(x[[name]])), names(x))
texts <- function(x) if (inherits(x, "units")) as.character(as.numeric(x)) else if (is.numeric(x) && !is.object(x)) trimws(formatC(x, digits = 10, format = "g")) else trimws(format(x))

map_part <- function(ticket, layer, has) {
  if (identical(as.integer(has), layer$edition)) return(line(ticket, "same"))
  file <- tempfile("chevron-map-", fileext = ".wkb")
  bytes <- unlist(layer$binary)
  writeBin(if (is.null(bytes)) raw() else bytes, file)
  columns <- columns_of(layer$value)
  crs <- layer$crs
  code <- if (is.na(crs)) NA else crs$epsg
  paste(c(
    line(ticket, "new", layer$edition, normalizePath(file, "/"), layer$how, layer$kind, length(layer$rows), layer$all),
    line(if (is.na(crs)) "" else crs$Name, if (is.na(code)) "" else code, if (is.na(crs)) "" else unit_of(crs)),
    if (length(columns)) line(columns) else "",
    if (length(columns)) line(vapply(columns, function(name) if (is_number(layer$value[[name]])) "#" else "", "")) else "",
    layer$findings
  ), collapse = "\n")
}

# All values of one column, in the order of the shapes.
values_part <- function(ticket, layer, column) {
  if (!column %in% columns_of(layer$value)) stop("This column is not there any more.", call. = FALSE)
  part <- layer$value[[column]][layer$rows]
  gone <- is.na(part)
  out <- cell(substr(enc2utf8(texts(part)), 1L, 120L))
  out[gone] <- "\x1f"
  paste(c(line(ticket, layer$edition, column, if (is_number(part)) "#" else ""), out), collapse = "\n")
}

# Everything that the table says about one shape.
place_part <- function(ticket, layer, shape) {
  row <- layer$rows[as.integer(shape) + 1L]
  if (is.na(row)) stop("This place is not there any more.", call. = FALSE)
  columns <- utils::head(columns_of(layer$value), 60L)
  values <- vapply(columns, function(name) {
    value <- layer$value[[name]][row]
    if (is.na(value)) "\x1f" else substr(enc2utf8(texts(value)), 1L, 300L)
  }, "")
  paste(c(line(ticket, layer$edition, shape, row), if (length(columns)) paste(cell(columns), ifelse(values == "\x1f", values, cell(values)), sep = "\t")), collapse = "\n")
}

look <- function(kind, name, asked, env, tell) {
  asked <- strsplit(asked, "\n", fixed = TRUE)[[1L]]
  if (!requireNamespace("sf", quietly = TRUE)) return(tell("mapless", paste0(asked[1L], "\nChevron reads maps with the R package sf, which is not installed.\ninstall.packages(\"sf\")")))
  tryCatch(
    suppressWarnings(suppressMessages({
      layer <- take_in(env, asked[2L], name)
      tell(kind, switch(kind,
        map = map_part(asked[1L], layer, asked[3L]),
        values = values_part(asked[1L], layer, paste(asked[-(1:2)], collapse = "\n")),
        place = place_part(asked[1L], layer, asked[3L])
      ))
    })),
    error = function(e) tell("mapless", paste0(asked[1L], "\n", conditionMessage(e)))
  )
}
