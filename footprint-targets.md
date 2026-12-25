# Footprint targets

Desired values, not hard limits; `cargo xtask footprint` reads them from this file and only warns on a miss.

Targets: RSS ~50 MB with no window open, ~80 MB with the main window open, each measured 10 s after reaching that state; ~0 % CPU when idle.
