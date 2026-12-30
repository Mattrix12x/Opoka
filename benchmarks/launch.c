/* Runs a program some times and measures each run: launch TIMES OUT PROGRAM ARGUMENT...
 *
 * For each run it prints the nanoseconds from the start to the end, the microseconds of all its processors, the most memory
 * that it (or one of its children) had in KiB, and its status. The output of the program goes to OUT. It is small and in C, because what starts a
 * program is part of what is measured: a child of Python has the memory of Python for a moment.
 */
#include <fcntl.h>
#include <stdio.h>
#include <stdlib.h>
#include <sys/resource.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

int main(int count, char **words) {
    if (count < 4) return 2;
    for (int left = atoi(words[1]); left > 0; left--) {
        int out = open(words[2], O_WRONLY | O_CREAT | O_TRUNC, 0644);
        struct timespec a, b;
        struct rusage used;
        int status = 0;
        clock_gettime(CLOCK_MONOTONIC, &a);
        pid_t child = vfork();
        if (child == 0) {
            dup2(out, 1);
            execvp(words[3], words + 3);
            _exit(127);
        }
        wait4(child, &status, 0, &used);
        clock_gettime(CLOCK_MONOTONIC, &b);
        close(out);
        printf("%lld %lld %ld %d\n", (b.tv_sec - a.tv_sec) * 1000000000LL + (b.tv_nsec - a.tv_nsec),
               (used.ru_utime.tv_sec + used.ru_stime.tv_sec) * 1000000LL + used.ru_utime.tv_usec + used.ru_stime.tv_usec, used.ru_maxrss, status);
    }
    return 0;
}
