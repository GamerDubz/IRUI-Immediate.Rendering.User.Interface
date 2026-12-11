import argparse
import csv
import os
from pathlib import Path
import subprocess
import sys

root = next(parent for parent in Path(__file__).resolve().parents if (parent / 'scripts' / 'benchmark.py').is_file())
sys.path.insert(0, str(root / 'scripts'))
from benchmark import STATS, timings, peak_windows


def main():
    parser = argparse.ArgumentParser(description='Rotate native Windows GPU frame measurements.')
    parser.add_argument('output', type=Path)
    parser.add_argument('fixtures', nargs='+', help='Framework name and executable path as name=path')
    parser.add_argument('--trials', type=int, default=5)
    args = parser.parse_args()
    if os.name != 'nt' or args.trials < 1:
        parser.error('Use Windows and at least one trial.')
    fixtures = [(name, Path(path).resolve(strict=True)) for name, path in (arg.split('=', 1) for arg in args.fixtures)]
    with args.output.open('x', encoding='utf-8', newline='') as output:
        columns = ['test', 'trial', 'framework', 'samples', *STATS, 'peak_rss_bytes', 'binary_bytes']
        writer = csv.DictWriter(output, columns, delimiter='\t')
        writer.writeheader()
        for trial in range(args.trials):
            scenarios = ('small', 'large', 'table')
            scenarios = scenarios[trial % 3:] + scenarios[:trial % 3]
            shift = trial % len(fixtures)
            for scenario in scenarios:
                for name, executable in fixtures[shift:] + fixtures[:shift]:
                    log = args.output.with_name(f'{args.output.stem}-{name}-{scenario}-{trial + 1}.log')
                    with log.open('wb') as stream:
                        command = [executable, f'--{scenario}']
                        with subprocess.Popen(command, stdout=stream, stderr=subprocess.STDOUT,
                                              creationflags=subprocess.CREATE_NO_WINDOW) as process:
                            try:
                                peak = peak_windows(process, 45)
                            except subprocess.TimeoutExpired:
                                process.kill()
                                raise RuntimeError(f'{name} timed out. See {log}')
                            if process.returncode:
                                raise RuntimeError(f'{name} exited with {process.returncode}. See {log}')
                    record, = timings(log.read_text(encoding='utf-8', errors='replace'))
                    if record['samples'] != 600 or scenario not in record.pop('workload'):
                        raise ValueError(f'Unexpected {name} result. See {log}')
                    writer.writerow(dict(test=scenario, trial=trial + 1, framework=name, **record,
                                         peak_rss_bytes=peak, binary_bytes=executable.stat().st_size))
                    output.flush()
                    print(f'{name} {scenario} trial {trial + 1}, {record["p50_us"]:.3f} µs p50', flush=True)


if __name__ == '__main__':
    main()
