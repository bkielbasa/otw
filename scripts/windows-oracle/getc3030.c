/* Where a stream is after ungetc (#3030): what ftell, fgetc and feof answer
 * after a character is given back, in text and in binary mode.
 *
 *   cl /nologo /W3 /MD getc3030.c
 *
 * Each line: MODE SCENARIO: the calls in order, each with its answer.
 */
#include <stdio.h>
#include <string.h>

static const char CONTENT[] = "ab\r\ncd\r\nef";
static const char *NAME = "getc3030.tmp";
static FILE *f;
static const char *mode_name;

static void begin(const char *mode, const char *scenario)
{
    f = fopen(NAME, mode);
    printf("%s %s:", mode_name, scenario);
}

static void end(void)
{
    printf("\n");
    fclose(f);
}

static void get(void)
{
    printf(" fgetc=%d", fgetc(f));
}

static void unget(int c)
{
    printf(" ungetc(%d)=%d", c, ungetc(c, f));
}

static void tell(void)
{
    printf(" ftell=%ld", ftell(f));
}

static void eof(void)
{
    printf(" feof=%d", feof(f) != 0);
}

static void run(const char *mode)
{
    int i;
    mode_name = mode[1] == 'b' ? "binary" : "text";

    /* The characters and where the stream is after each. */
    begin(mode, "read");
    for (i = 0; i < 4; i++) {
        get();
        tell();
    }
    end();

    /* The character just read, given back: a letter, then the line's end. */
    begin(mode, "same-letter");
    get(); get(); unget('b'); tell(); get(); tell();
    end();
    begin(mode, "same-newline");
    get(); get(); get(); unget('\n'); tell(); get(); tell(); get(); tell();
    end();

    /* Another character than the one read. */
    begin(mode, "other");
    get(); get(); unget('x'); tell(); get(); tell(); get(); tell();
    end();
    begin(mode, "other-for-newline");
    get(); get(); get(); unget('x'); tell(); get(); tell(); get(); tell();
    end();

    /* Before anything was read, and after fseek to the start. */
    begin(mode, "at-open");
    unget('q'); tell(); get(); get(); tell();
    end();
    begin(mode, "after-fseek");
    get(); get(); printf(" fseek=%d", fseek(f, 0, SEEK_SET)); unget('q'); tell(); get(); get(); tell();
    end();

    /* The first character of the buffer, given back. */
    begin(mode, "first");
    get(); unget('a'); tell(); get(); tell();
    end();

    /* EOF, and a value that is no character. */
    begin(mode, "eof-value");
    get(); unget(EOF); tell(); get();
    end();
    begin(mode, "wide-value");
    get(); get(); unget(0x162); tell(); get(); tell();
    end();

    /* Two in a row. */
    begin(mode, "two");
    get(); get(); get(); unget('\n'); unget('b'); tell(); get(); get(); get(); tell();
    end();

    /* At the file's end. */
    begin(mode, "at-end");
    for (i = 0; i < 12 && fgetc(f) != EOF; i++) {
    }
    printf(" read=%d", i);
    eof(); tell(); unget('f'); eof(); tell(); get(); eof(); get(); eof();
    end();

    /* fseek from where the stream is, after a character came back. */
    begin(mode, "seek-cur");
    get(); get(); get(); unget('\n'); printf(" fseek=%d", fseek(f, 0, SEEK_CUR)); tell(); get(); get(); tell();
    end();
}

int main(void)
{
    f = fopen(NAME, "wb");
    fwrite(CONTENT, 1, strlen(CONTENT), f);
    fclose(f);
    run("r");
    run("rb");
    remove(NAME);
    return 0;
}
