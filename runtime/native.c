/* Pinkybit native runtime, embedded in each generated C translation unit. */
#include <inttypes.h>
#include <signal.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>

static int pinkybit_argc;
static char **pinkybit_argv;
static unsigned int pinkybit_call_depth;

static void pinkybit_init(int argc, char **argv) {
    pinkybit_argc = argc;
    pinkybit_argv = argv;
#ifdef SIGPIPE
    /* A closed output pipe is reported as an ordinary output failure. */
    signal(SIGPIPE, SIG_IGN);
#endif
}

/* Preserve the source symbol in a valid JSON string, including escaped bytes. */
static void pinkybit_json_string(const char *value) {
    fputc('"', stderr);
    for (const unsigned char *p = (const unsigned char *)value; *p; ++p) {
        switch (*p) {
        case '"': fputs("\\\"", stderr); break;
        case '\\': fputs("\\\\", stderr); break;
        default:
            if (*p < 0x20)
                fprintf(stderr, "\\u%04x", (unsigned int)*p);
            else
                fputc(*p, stderr);
        }
    }
    fputc('"', stderr);
}

static _Noreturn void pinkybit_diagnostic(const char *code, const char *message,
        const char *symbol, size_t start, size_t end, int64_t index, size_t length) {
    fputs("{\"code\":", stderr);
    pinkybit_json_string(code);
    fputs(",\"message\":", stderr);
    pinkybit_json_string(message);
    fputs(",\"symbol\":", stderr);
    pinkybit_json_string(symbol);
    if (length != 0)
        fprintf(stderr, ",\"actual\":%" PRId64 ",\"expected\":{\"min\":0,\"max_exclusive\":%zu}",
                index, length);
    fprintf(stderr, ",\"span\":{\"start\":%zu,\"end\":%zu}}\n", start, end);
    fflush(stderr);
    exit(EXIT_FAILURE);
}

static _Noreturn void pinkybit_fail(const char *code, const char *message,
                                 const char *symbol, size_t start, size_t end) {
    pinkybit_diagnostic(code, message, symbol, start, end, 0, 0);
}

/* Limit recursive call depth even when optimization is disabled. */
static inline void pinkybit_enter(const char *symbol, size_t start, size_t end) {
    if (pinkybit_call_depth == 512)
        pinkybit_fail("PINKYBIT_RUNTIME_CALL_DEPTH", "maximum call depth (512) exceeded", symbol, start, end);
    ++pinkybit_call_depth;
}

static inline void pinkybit_leave(void) {
    --pinkybit_call_depth;
}

static inline int64_t pinkybit_check_index(int64_t index, size_t length, const char *symbol,
                                     size_t start, size_t end) {
    if (index < 0 || (uint64_t)index >= length) {
        char message[128];
        snprintf(message, sizeof(message), "array index %" PRId64 " outside [0, %zu)", index, length);
        pinkybit_diagnostic("PINKYBIT_RUNTIME_BOUNDS", message, symbol, start, end, index, length);
    }
    return index;
}

static inline int64_t pinkybit_add(int64_t a, int64_t b, const char *symbol,
                                size_t start, size_t end) {
    int64_t result;
    if (__builtin_add_overflow(a, b, &result))
        pinkybit_fail("PINKYBIT_RUNTIME_OVERFLOW", "integer addition overflow", symbol, start, end);
    return result;
}

static inline int64_t pinkybit_sub(int64_t a, int64_t b, const char *symbol,
                                size_t start, size_t end) {
    int64_t result;
    if (__builtin_sub_overflow(a, b, &result))
        pinkybit_fail("PINKYBIT_RUNTIME_OVERFLOW", "integer subtraction overflow", symbol, start, end);
    return result;
}

static inline int64_t pinkybit_mul(int64_t a, int64_t b, const char *symbol,
                                size_t start, size_t end) {
    int64_t result;
    if (__builtin_mul_overflow(a, b, &result))
        pinkybit_fail("PINKYBIT_RUNTIME_OVERFLOW", "integer multiplication overflow", symbol, start, end);
    return result;
}

static inline int64_t pinkybit_div(int64_t a, int64_t b, const char *symbol,
                                size_t start, size_t end) {
    if (b == 0)
        pinkybit_fail("PINKYBIT_RUNTIME_DIV_ZERO", "integer division by zero", symbol, start, end);
    if (a == INT64_MIN && b == -1)
        pinkybit_fail("PINKYBIT_RUNTIME_OVERFLOW", "integer division overflow", symbol, start, end);
    return a / b;
}

static inline int64_t pinkybit_rem(int64_t a, int64_t b, const char *symbol,
                                size_t start, size_t end) {
    if (b == 0)
        pinkybit_fail("PINKYBIT_RUNTIME_DIV_ZERO", "integer remainder by zero", symbol, start, end);
    if (a == INT64_MIN && b == -1)
        pinkybit_fail("PINKYBIT_RUNTIME_OVERFLOW", "integer remainder overflow", symbol, start, end);
    return a % b;
}

static inline int64_t pinkybit_abs(int64_t value, const char *symbol,
                                size_t start, size_t end) {
    if (value == INT64_MIN)
        pinkybit_fail("PINKYBIT_RUNTIME_OVERFLOW", "integer absolute value overflow", symbol, start, end);
    return value < 0 ? -value : value;
}

static inline int64_t pinkybit_min(int64_t a, int64_t b) {
    return a < b ? a : b;
}

static inline int64_t pinkybit_max(int64_t a, int64_t b) {
    return a > b ? a : b;
}

static int64_t pinkybit_arg(int64_t index, const char *symbol,
                        size_t start, size_t end) {
    if (index < 0 || pinkybit_argc <= 1 || index >= (int64_t)pinkybit_argc - 1)
        pinkybit_fail("PINKYBIT_RUNTIME_ARG", "argument index unavailable", symbol, start, end);

    const unsigned char *p = (const unsigned char *)pinkybit_argv[index + 1];
    int negative = *p == '-';
    if (*p == '-' || *p == '+')
        ++p;
    if (*p == '\0')
        pinkybit_fail("PINKYBIT_RUNTIME_ARG", "expected a signed decimal int", symbol, start, end);

    uint64_t limit = (uint64_t)INT64_MAX + (uint64_t)negative;
    uint64_t value = 0;
    for (; *p; ++p) {
        if (*p < '0' || *p > '9')
            pinkybit_fail("PINKYBIT_RUNTIME_ARG", "expected a signed decimal int", symbol, start, end);
        uint64_t digit = (uint64_t)(*p - '0');
        if (value > (limit - digit) / 10)
            pinkybit_fail("PINKYBIT_RUNTIME_ARG", "argument outside signed int range", symbol, start, end);
        value = value * 10 + digit;
    }

    if (negative && value == limit)
        return INT64_MIN;
    return negative ? -(int64_t)value : (int64_t)value;
}

static void pinkybit_print(int64_t value, const char *symbol, size_t start, size_t end) {
    if (printf("%" PRId64 "\n", value) < 0 || fflush(stdout) == EOF)
        pinkybit_fail("PINKYBIT_RUNTIME_OUTPUT", "failed to write standard output", symbol, start, end);
}
