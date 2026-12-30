# Benchmarks

[docs/PERFORMANCE.md](../docs/PERFORMANCE.md) says what is compared, why it is fair, and what the numbers mean.

| Where | What |
|---|---|
| `kernels/` | 13 programs that do the same work in Opoka, C, C++, Rust and Zig: loops over arrays, floats, bytes, whole numbers, recursion, allocation, trait objects, a hash table, text |
| `library/` | four that use what each language comes with |
| `start/` | the smallest program |
| `generate.py` | writes the same large program in each language |
| `compare.py` | builds, runs and measures all of these, and keeps what it finds in `results/` |
| `launch.c` | starts a program and measures its time and memory |
| `run.py` | only Opoka and C, for work on the optimiser: with a profile, with each pass left out |
| `tune.py` | searches for better decisions of the optimiser |

```sh
python3 benchmarks/compare.py speed --only sort,crc
python3 benchmarks/compare.py show        # the tables below
python3 benchmarks/run.py --each          # with each pass of the optimiser left out
python3 benchmarks/tune.py benchmarks/kernels/text.op
```

## Results

2026-12-27, x86-64 (Xeon, 2.1 GHz), 2 cores of a shared cloud machine. "against Opoka" is the geometric mean of the ratios.

### Milliseconds

| | Opoka | Opoka, Cranelift | Opoka, not optimised | C, gcc -O2 | C, gcc -O3 | C, clang -O3 | C++, g++ -O3 | C++, clang++ -O3 | Rust | Rust, with checks | Zig, ReleaseFast | Zig, ReleaseSafe |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| bodies | 191 | 276 | 293 | 249 | 247 | 251 | 248 | 248 | 195 | 200 | 192 | 196 |
| calls | 717 | 839 | 1843 | 357 | 358 | 636 | 369 | 768 | 758 | 1146 | 693 | 1321 |
| crc | 485 | 483 | 1965 | 475 | 480 | 499 | 501 | 500 | 482 | 475 | 497 | 468 |
| mandelbrot | 350 | 333 | 358 | 361 | 361 | 370 | 359 | 363 | 351 | 361 | 299 | 344 |
| matrix | 159 | 324 | 1575 | 169 | 145 | 165 | 127 | 146 | 159 | 158 | 231 | 250 |
| numbers | 547 | 916 | 869 | 496 | 540 | 404 | 528 | 412 | 421 | 729 | 421 | 612 |
| shapes | 904 | 568 | 601 | 580 | 583 | 919 | 731 | 1070 | 494 | 486 | 892 | 903 |
| sieve | 136 | 147 | 314 | 127 | 126 | 133 | 161 | 153 | 141 | 132 | 130 | 130 |
| sort | 407 | 515 | 919 | 395 | 398 | 369 | 392 | 382 | 403 | 405 | 366 | 404 |
| table | 187 | 224 | 517 | 182 | 172 | 184 | 167 | 183 | 188 | 182 | 161 | 193 |
| text | 147 | 343 | 976 | 258 | 257 | 251 | 70 | 64 | 147 | 156 | 126 | 135 |
| tokens | 122 | 204 | 830 | 143 | 111 | 114 | 129 | 104 | 132 | 122 | 108 | 141 |
| trees | 71 | 106 | 144 | 84 | 80 | 89 | 89 | 96 | 74 | 79 | 86 | 86 |
| lines | 63 | 218 | 605 | 166 | 168 | 166 | 146 | 143 | 96 | 96 | 54 | 68 |
| order | 200 | 369 | 1965 | 595 | 588 | 615 | 407 | 356 | 180 | 183 | 528 | 619 |
| threads | 452 | 452 | 429 | 445 | 445 | 438 | 441 | 437 | 453 | 457 | 452 | 454 |
| words | 227 | 491 | 1492 | |  | | 401 | 400 | 302 | 300 | 210 | 256 |
| against Opoka | 1.00 | 1.43 | 3.00 | 1.13 | 1.10 | 1.18 | 1.05 | 1.09 | 1.00 | 1.05 | 1.02 | 1.17 |

### Most memory, MB

| | Opoka | Opoka, Cranelift | Opoka, not optimised | C, gcc -O2 | C, gcc -O3 | C, clang -O3 | C++, g++ -O3 | C++, clang++ -O3 | Rust | Rust, with checks | Zig, ReleaseFast | Zig, ReleaseSafe |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| bodies | 1.3 | 1.3 | 1.3 | 1.6 | 1.6 | 1.6 | 1.6 | 1.6 | 2.2 | 2.2 | 2.1 | 2.1 |
| calls | 1.4 | 1.4 | 1.5 | 1.7 | 1.7 | 1.7 | 3.5 | 3.5 | 2.2 | 2.3 | 2.2 | 2.3 |
| crc | 2.3 | 2.3 | 2.3 | 2.6 | 2.6 | 2.6 | 5.4 | 5.4 | 3.0 | 3.0 | 3.1 | 3.1 |
| mandelbrot | 1.3 | 1.3 | 1.3 | 1.6 | 1.6 | 1.6 | 3.3 | 3.3 | 2.2 | 2.2 | 2.1 | 2.0 |
| matrix | 8.0 | 8.0 | 8.1 | 7.3 | 7.3 | 7.3 | 10.7 | 10.7 | 7.8 | 7.8 | 8.4 | 8.4 |
| numbers | 1.3 | 1.3 | 1.3 | 1.6 | 1.6 | 1.6 | 3.4 | 3.4 | 2.1 | 2.1 | 2.0 | 2.0 |
| shapes | 1.4 | 1.4 | 1.4 | 1.8 | 1.8 | 1.8 | 3.7 | 3.8 | 2.2 | 2.2 | 2.1 | 2.1 |
| sieve | 20.4 | 20.4 | 20.4 | 20.7 | 20.7 | 20.7 | 54.5 | 54.5 | 21.1 | 21.2 | 21.1 | 21.1 |
| sort | 16.7 | 16.7 | 16.7 | 17.0 | 17.0 | 17.0 | 34.7 | 34.7 | 17.4 | 17.4 | 17.2 | 17.4 |
| table | 17.3 | 17.3 | 17.3 | 17.6 | 17.6 | 17.6 | 19.4 | 19.4 | 18.2 | 18.2 | 18.1 | 18.1 |
| text | 1.3 | 1.3 | 1.3 | 1.5 | 1.5 | 1.5 | 3.4 | 3.4 | 2.1 | 2.1 | 2.1 | 2.0 |
| tokens | 3.8 | 3.8 | 3.8 | 4.1 | 4.1 | 4.1 | 9.8 | 9.8 | 4.5 | 4.6 | 4.4 | 4.4 |
| trees | 9.3 | 9.3 | 9.3 | 9.6 | 9.6 | 9.6 | 11.4 | 11.3 | 10.2 | 10.2 | 10.1 | 10.0 |
| lines | 1.4 | 1.4 | 1.4 | 1.6 | 1.6 | 1.6 | 3.4 | 3.4 | 2.1 | 2.2 | 2.1 | 2.0 |
| order | 78.4 | 78.4 | 78.4 | 62.7 | 62.7 | 62.7 | 78.9 | 78.9 | 79.1 | 79.1 | 78.3 | 78.4 |
| threads | 1.8 | 1.8 | 1.8 | 1.8 | 1.8 | 1.8 | 3.8 | 3.8 | 2.4 | 2.4 | 2.9 | 2.9 |
| words | 29.8 | 29.8 | 29.8 | |  | | 53.2 | 53.2 | 28.0 | 28.1 | 29.3 | 29.3 |
| against Opoka | 1.00 | 1.00 | 1.01 | 1.09 | 1.09 | 1.09 | 1.95 | 1.96 | 1.28 | 1.29 | 1.29 | 1.29 |

### Size of the program without names, KB

| | Opoka | Opoka, Cranelift | Opoka, not optimised | C, gcc -O2 | C, gcc -O3 | C, clang -O3 | C++, g++ -O3 | C++, clang++ -O3 | Rust | Rust, with checks | Zig, ReleaseFast | Zig, ReleaseSafe |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| bodies | 23 | 35 | 39 | 14 | 14 | 15 | 14 | 15 | 370 | 370 | 479 | 595 |
| calls | 18 | 18 | 27 | 14 | 14 | 15 | 14 | 15 | 343 | 343 | 460 | 577 |
| crc | 18 | 18 | 27 | 14 | 14 | 15 | 15 | 15 | 344 | 344 | 460 | 577 |
| mandelbrot | 18 | 18 | 27 | 14 | 14 | 15 | 14 | 15 | 343 | 343 | 460 | 577 |
| matrix | 27 | 35 | 43 | 14 | 14 | 15 | 15 | 15 | 369 | 369 | 477 | 594 |
| numbers | 18 | 18 | 27 | 14 | 14 | 15 | 14 | 15 | 343 | 343 | 461 | 577 |
| shapes | 23 | 35 | 43 | 15 | 15 | 15 | 15 | 15 | 368 | 368 | 476 | 593 |
| sieve | 18 | 18 | 27 | 14 | 14 | 15 | 15 | 15 | 343 | 344 | 460 | 577 |
| sort | 18 | 18 | 27 | 14 | 14 | 15 | 15 | 15 | 344 | 344 | 460 | 578 |
| table | 18 | 18 | 27 | 14 | 14 | 15 | 15 | 15 | 343 | 343 | 461 | 577 |
| text | 18 | 18 | 27 | 14 | 14 | 15 | 14 | 15 | 345 | 345 | 461 | 577 |
| tokens | 18 | 18 | 31 | 14 | 14 | 15 | 15 | 15 | 344 | 345 | 461 | 578 |
| trees | 18 | 22 | 27 | 19 | 19 | 15 | 35 | 15 | 344 | 344 | 460 | 577 |
| lines | 18 | 18 | 31 | 14 | 14 | 15 | 14 | 15 | 352 | 352 | 460 | 577 |
| order | 23 | 27 | 47 | 14 | 14 | 15 | 27 | 27 | 358 | 358 | 503 | 627 |
| threads | 18 | 18 | 27 | 14 | 14 | 15 | 15 | 15 | 366 | 367 | 460 | 577 |
| words | 27 | 35 | 55 | |  | | 27 | 23 | 367 | 367 | 488 | 606 |
| against Opoka | 1.00 | 1.11 | 1.59 | 0.75 | 0.75 | 0.74 | 0.83 | 0.78 | 17.67 | 17.68 | 23.46 | 29.34 |

### Millions of instructions

| | Opoka | Opoka, not optimised | C, gcc -O2 | C, clang -O3 | Rust | Rust, with checks | Zig, ReleaseFast | Zig, ReleaseSafe | C, gcc -O0 | Rust, not optimised |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| bodies | 1750 | 5210 | 2760 | 2660 | 1800 | 1800 | 1771 | 1806 | 14705 | 16870 |
| calls | 9259 | 19034 | 6516 | 8885 | 8840 | 12952 | 9698 | 13953 | 15566 | 22404 |
| crc | 1311 | 29471 | 1603 | 1302 | 1301 | 1301 | 1312 | 1313 | 3815 | 9105 |
| mandelbrot | 2059 | 3065 | 2262 | 2065 | 1934 | 1934 | 1934 | 1935 | 3370 | 10579 |
| matrix | 1702 | 29634 | 2024 | 1522 | 1521 | 1521 | 2779 | 4291 | 16551 | 65713 |
| numbers | 2534 | 3579 | 1807 | 2714 | 2714 | 2991 | 2718 | 3180 | 3513 | 7691 |
| shapes | 2902 | 4809 | 2501 | 2901 | 2902 | 2902 | 3502 | 3302 | 6002 | 9120 |
| sieve | 696 | 4034 | 436 | 523 | 460 | 461 | 583 | 606 | 913 | 5614 |
| sort | 1125 | 6485 | 1090 | 978 | 1084 | 1203 | 1394 | 1691 | 1849 | 14396 |
| table | 740 | 2754 | 703 | 747 | 707 | 724 | 727 | 748 | 1311 | 2857 |
| text | 2105 | 12092 | 4112 | 3933 | 2125 | 2419 | 1187 | 1777 | 4703 | 9614 |
| tokens | 1841 | 8502 | 1916 | 1736 | 1334 | 1419 | 1582 | 1641 | 7355 | 8377 |
| trees | 805 | 1490 | 794 | 804 | 858 | 874 | 831 | 878 | 896 | 1559 |
| lines | 866 | 7675 | 2408 | 2404 | 1497 | 1497 | 484 | 1031 | 2412 | 3567 |
| order | 1300 | 14871 | 2865 | 2779 | 1411 | 1411 | 2302 | 3736 | 3850 | 27810 |
| threads | 5742 | 7224 | 4776 | 5738 | 5732 | 7150 | 5737 | 6214 | 5322 | 15009 |
| words | 1211 | 12194 | |  | 2409 | 2419 | 1095 | 2061 | | 11269 |
| against Opoka | 1.00 | 4.33 | 1.12 | 1.15 | 1.03 | 1.09 | 1.00 | 1.23 | 2.28 | 5.84 |

### The smallest program

#### Milliseconds

| | Opoka | Opoka, Cranelift | Opoka, not optimised | C, gcc -O2 | C, gcc -O3 | C, clang -O3 | C++, g++ -O3 | C++, clang++ -O3 | Rust | Rust, with checks | Zig, ReleaseFast | Zig, ReleaseSafe |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| hello | 0.91 | 0.89 | 0.91 | 0.91 | 0.92 | 0.92 | 1.53 | 1.53 | 1.14 | 1.14 | 1.14 | 1.26 |
| against Opoka | 1.00 | 0.98 | 0.99 | 1.00 | 1.01 | 1.01 | 1.68 | 1.68 | 1.25 | 1.25 | 1.24 | 1.38 |

#### Most memory, MB

| | Opoka | Opoka, Cranelift | Opoka, not optimised | C, gcc -O2 | C, gcc -O3 | C, clang -O3 | C++, g++ -O3 | C++, clang++ -O3 | Rust | Rust, with checks | Zig, ReleaseFast | Zig, ReleaseSafe |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| hello | 1.3 | 1.3 | 1.3 | 1.2 | 1.2 | 1.2 | 3.4 | 3.4 | 2.2 | 2.2 | 2.1 | 2.1 |
| against Opoka | 1.00 | 1.00 | 1.00 | 0.94 | 0.94 | 0.94 | 2.67 | 2.67 | 1.69 | 1.71 | 1.66 | 1.67 |

#### Size of the program without names, KB

| | Opoka | Opoka, Cranelift | Opoka, not optimised | C, gcc -O2 | C, gcc -O3 | C, clang -O3 | C++, g++ -O3 | C++, clang++ -O3 | Rust | Rust, with checks | Zig, ReleaseFast | Zig, ReleaseSafe |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| hello | 14 | 14 | 14 | 14 | 14 | 15 | 14 | 15 | 343 | 343 | 459 | 576 |
| against Opoka | 1.00 | 1.00 | 1.00 | 1.02 | 1.02 | 1.02 | 1.02 | 1.02 | 24.05 | 24.05 | 32.24 | 40.45 |

### Compiling, quick: 2000 functions in 20 files

| | s | on one processor | after a change | nothing changed | MB |
|---|---:|---:|---:|---:|---:|
| Opoka | 1.29 | 1.65 | 0.73 | 0.16 | 258 |
| C, gcc -O0 | 1.26 | 2.43 | 0.14 | 0.00 | 28 |
| C, clang -O0 | 0.53 | 0.95 | 0.08 | 0.00 | 83 |
| C++, g++ -O0 | 2.69 | 5.08 | 0.29 | 0.00 | 74 |
| Rust | 1.67 | 1.77 | 0.41 | 0.36 | 264 |
| Zig | 0.92 | 1.20 | 0.87 | 0.88 | 148 |

### Compiling, optimised: 2000 functions in 20 files

| | s | on one processor | after a change | nothing changed | MB |
|---|---:|---:|---:|---:|---:|
| Opoka | 6.20 | 11.38 | 1.49 | 0.16 | 296 |
| Opoka, Cranelift | 3.39 | 5.85 | 0.90 | 0.15 | 297 |
| C, gcc -O2 | 5.82 | 11.64 | 0.60 | 0.00 | 40 |
| C, clang -O3 | 6.95 | 13.68 | 0.71 | 0.00 | 96 |
| C++, g++ -O2 | 7.16 | 14.06 | 0.74 | 0.00 | 77 |
| Rust | 6.52 | 11.60 | 0.77 | 0.34 | 414 |
| Zig | 134.01 | 132.57 | 134.87 | 135.20 | 1307 |

### Only checking: 2000 functions in 20 files

| | s | on one processor | after a change | nothing changed | MB |
|---|---:|---:|---:|---:|---:|
| Opoka | 0.45 | 0.52 | 0.22 | 0.20 | 143 |
| C, gcc | 0.17 | 0.17 | 0.17 | 0.17 | 13 |
| C++, g++ | 1.77 | 1.78 | 1.78 | 1.78 | 68 |
| Rust | 1.12 | 1.11 | 0.27 | 0.25 | 225 |
| Zig | 0.48 | 0.38 | 0.43 | 0.43 | 107 |

## With each pass of the optimiser left out

By Cranelift, medians of 3 runs. They are from just before `memory` learned to put loads together from pieces, which
makes `text` 16 % faster and leaves the others as they were. `docs/OPTIMISER.md` (§9) says what follows from it.

| | with LLVM | Cranelift | no inline | no simplify | no flow | no thread | no hoist | no memory | no ranges | no dead | no guard | no repeat | gcc -O2 | clang -O3 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| bodies | 191 | 281 | 277 | 276 | 282 | 279 | 293 | 284 | 284 | 285 | 278 | 279 | 242 | 241 |
| calls | 730 | 903 | 919 | 951 | 899 | 888 | 895 | 866 | 835 | 899 | 868 | 1889 | 343 | 627 |
| crc | 502 | 502 | 508 | 503 | 501 | 502 | 500 | 1963 | 501 | 502 | 495 | 500 | 504 | 500 |
| mandelbrot | 396 | 405 | 398 | 403 | 383 | 392 | 405 | 405 | 398 | 395 | 391 | 388 | 366 | 369 |
| matrix | 172 | 333 | 2142 | 372 | 319 | 363 | 382 | 465 | 475 | 337 | 470 | 316 | 172 | 170 |
| numbers | 563 | 876 | 908 | 895 | 831 | 703 | 797 | 889 | 811 | 826 | 818 | 833 | 488 | 398 |
| shapes | 927 | 602 | 541 | 535 | 597 | 659 | 599 | 533 | 593 | 573 | 573 | 596 | 585 | 925 |
| sieve | 137 | 148 | 300 | 155 | 158 | 155 | 166 | 164 | 165 | 161 | 146 | 150 | 127 | 131 |
| sort | 413 | 520 | 930 | 499 | 526 | 537 | 515 | 551 | 595 | 531 | 532 | 515 | 388 | 386 |
| table | 169 | 258 | 612 | 290 | 298 | 234 | 235 | 240 | 230 | 231 | 246 | 199 | 191 | 172 |
| text | 531 | 850 | 3324 | 807 | 759 | 846 | 800 | 833 | 875 | 709 | 791 | 810 | 257 | 255 |
| tokens | 123 | 195 | 610 | 203 | 229 | 310 | 195 | 179 | 180 | 236 | 187 | 200 | 151 | 116 |
| trees | 76 | 100 | 135 | 95 | 97 | 102 | 96 | 98 | 102 | 101 | 97 | 96 | 82 | 88 |
| against clang | 1.09 | 1.40 | 2.34 | 1.41 | 1.40 | 1.43 | 1.39 | 1.57 | 1.42 | 1.38 | 1.39 | 1.42 | 0.96 | 1.00 |

## Older

`loads/` has a sieve, a product of matrices and a hash in one program, from before there was an optimiser.

| Date | Opoka | C (GCC 13.3 `-O2`) |
|---|---|---|
| 2026-12-22 | 1.07 s | 0.40 s |
| 2026-12-23, code from LIR | 1.03 s | 0.43 s |
| 2026-12-23, `--release` | 0.39 to 0.42 s | 0.37 to 0.40 s |
