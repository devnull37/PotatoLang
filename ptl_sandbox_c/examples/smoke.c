/* A C host for libptl_sandbox_c: eval, a host tool, compile once / run many.
 *
 * From the repository root:
 *   cc -Wall -Wextra -o smoke ptl_sandbox_c/examples/smoke.c -Iptl_sandbox_c/include \
 *      -Lpotato_lang/target/release -lptl_sandbox_c -Wl,-rpath,$PWD/potato_lang/target/release
 *   ./smoke
 */
#include <stdio.h>
#include <string.h>

#include "ptl_sandbox.h"

/* tools.double(n): the reply text is copied by the library before reply() returns. */
static void tool(void *user_data, const char *name, const char *args_json, PtlToolReply reply, void *ctx) {
    int *calls = (int *)user_data;
    char buf[64];
    long n = 0;
    (*calls)++;
    if (strcmp(name, "double") != 0 || sscanf(args_json, "[%ld]", &n) != 1) {
        reply(ctx, "double(n: int)", 1);
        return;
    }
    snprintf(buf, sizeof buf, "%ld", 2 * n);
    reply(ctx, buf, 0);
}

int main(void) {
    int calls = 0, failed = 0;
    printf("ptl_sandbox %s\n", ptl_sandbox_version());

    char *r = ptl_sandbox_eval_json("{\"code\": \"sum(x * x for x in range(10))\"}");
    printf("eval: %s\n", r);
    failed |= strstr(r, "\"result\":285") == NULL;
    ptl_sandbox_free_string(r);

    r = ptl_sandbox_eval_with_tools_json("{\"code\": \"[tools.double(i) for i in range(3)]\", \"tools\": [\"double\"]}", tool, &calls);
    printf("tools: %s\n", r);
    failed |= strstr(r, "\"result\":[0, 2, 4]") == NULL || calls != 3;
    ptl_sandbox_free_string(r);

    r = ptl_sandbox_eval_json("{\"code\": \"import os\\nos.listdir('/')\"}");
    failed |= strstr(r, "\"R222\"") == NULL;
    ptl_sandbox_free_string(r);

    char *err = NULL;
    PtlCompiledProgram *p = ptl_sandbox_compile("n * 2", "py", &err);
    failed |= p != NULL || err == NULL; /* `n` is unbound without inputs */
    ptl_sandbox_free_string(err);

    p = ptl_sandbox_compile_json("{\"code\": \"n * 2\", \"inputs\": {\"n\": 21}}", &err);
    failed |= p == NULL;
    for (int i = 0; p && i < 3; i++) {
        r = ptl_sandbox_eval_compiled_json(p, "{\"inputs\": {\"n\": 21}}");
        failed |= strstr(r, "\"result\":42") == NULL;
        if (i == 0) printf("compiled %.12s...: %s\n", ptl_sandbox_program_sha256(p), r);
        ptl_sandbox_free_string(r);
    }
    ptl_sandbox_free_program(p);

    puts(failed ? "FAILED" : "ok");
    return failed;
}
