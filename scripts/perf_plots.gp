# Renders the README performance plots from assets/data/*.csv.
# Usage: gnuplot scripts/perf_plots.gp   (run from the repo root)
# Column order must match examples/perf_sweep.rs (NAMES).

set terminal svg size 900,540 dynamic enhanced
set datafile separator comma
set datafile missing 'nan'
set style data linespoints
set key top left
set grid
set ylabel 'median time (ms)'

# --- size sweep: log-log -------------------------------------------------
set output 'assets/size_sweep.svg'
set logscale xy 10
set xlabel 'nodes (density 0.1, weights 1..=100)'
plot for [col=2:9] 'assets/data/size_sweep.csv' using 1:col with linespoints title columnhead(col)

# --- density sweep: linear x, log y --------------------------------------
set output 'assets/density_sweep.svg'
unset logscale x
set logscale y 10
set xlabel 'edge density (n = 2000, weights 1..=100)'
plot for [col=2:9] 'assets/data/density_sweep.csv' using 1:col with linespoints title columnhead(col)

# --- weight-range sweep: log-log; Dial drops out past its 10M guard ------
set output 'assets/weight_sweep.svg'
set logscale x 10
set xlabel 'maximum edge weight (n = 1000, density 0.05)'
plot for [col=2:9] 'assets/data/weight_sweep.csv' using 1:col with linespoints title columnhead(col)

# --- thread scaling: powers-of-two x --------------------------------------
set output 'assets/thread_sweep.svg'
unset logscale y
set logscale x 2
set xlabel 'rayon threads for delta_par (n = 20000, density 0.1, weights 1..=100)'
plot for [col=2:4] 'assets/data/thread_sweep.csv' using 1:col with linespoints title columnhead(col)
