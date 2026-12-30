# Renders the README performance plots from assets/data/*.csv.
# Usage: gnuplot scripts/perf_plots.gp   (run from the repo root)
# Column order must match examples/perf_sweep.rs (NAMES).
#
# Dark theme, rendered as PNG via pngcairo: raster output bakes the marker
# colours in explicitly, so the plots are legible on GitHub's/crates.io's
# dark theme (a self-contained dark panel is equally readable on light
# pages). The SVG terminal's point symbols rely on `currentColor`
# indirection, which some viewers/sanitisers drop, leaving black markers.

set terminal pngcairo size 900,540 noenhanced background '#0d1117' font 'Arial,12'

set border lc rgb '#e6edf3'
set xtics tc rgb '#e6edf3'
set ytics tc rgb '#e6edf3'
set key textcolor rgb '#e6edf3'
set grid lc rgb '#3d444d'

# Bright series palette (readable on the dark background); order matches
# the CSV columns: binary, fib_safe, fib_unsafe, pairing, radix, dial,
# delta, delta_par.
set linetype 1 lc rgb '#58a6ff'
set linetype 2 lc rgb '#3fb950'
set linetype 3 lc rgb '#39c5cf'
set linetype 4 lc rgb '#bc8cff'
set linetype 5 lc rgb '#f85149'
set linetype 6 lc rgb '#e3b341'
set linetype 7 lc rgb '#f0883e'
set linetype 8 lc rgb '#ff7b72'

set datafile separator comma
set datafile missing 'nan'
set style data linespoints
set key top left
set ylabel 'median time (ms)' tc rgb '#e6edf3'

# --- size sweep: log-log -------------------------------------------------
set output 'assets/size_sweep.png'
set logscale xy 10
set xlabel 'nodes (density 0.1, weights 1..=100)' tc rgb '#e6edf3'
plot for [col=2:9] 'assets/data/size_sweep.csv' using 1:col with linespoints linewidth 2 pointtype (col+4) pointsize 0.8 title columnhead(col)

# --- density sweep: linear x, log y --------------------------------------
set output 'assets/density_sweep.png'
unset logscale x
set logscale y 10
set xlabel 'edge density (n = 2000, weights 1..=100)' tc rgb '#e6edf3'
plot for [col=2:9] 'assets/data/density_sweep.csv' using 1:col with linespoints linewidth 2 pointtype (col+4) pointsize 0.8 title columnhead(col)

# --- weight-range sweep: log-log; Dial drops out past its 10M guard ------
set output 'assets/weight_sweep.png'
set logscale x 10
set xlabel 'maximum edge weight (n = 1000, density 0.05)' tc rgb '#e6edf3'
plot for [col=2:9] 'assets/data/weight_sweep.csv' using 1:col with linespoints linewidth 2 pointtype (col+4) pointsize 0.8 title columnhead(col)

# --- thread scaling: powers-of-two x --------------------------------------
set output 'assets/thread_sweep.png'
unset logscale y
set logscale x 2
set xlabel 'rayon threads for delta_par (n = 20000, density 0.1, weights 1..=100)' tc rgb '#e6edf3'
plot for [col=2:4] 'assets/data/thread_sweep.csv' using 1:col with linespoints linewidth 2 pointtype (col+4) pointsize 0.8 title columnhead(col)
