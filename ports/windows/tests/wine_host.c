// Test window for wine_smoke.py: a plain and a password field that write their text to files.
// Their positions on screen go to a third one.
// wine_host.exe <path prefix>
// wine_host.exe --type <text>: types lowercase text, "\n" for Enter, into the focused window
#include <stdio.h>
#include <windows.h>

static const char *prefix;
static HWND edits[2];

static void save(int i) {
    WCHAR text[1024];
    char utf8[4096], path[MAX_PATH];
    int length = GetWindowTextW(edits[i], text, 1024);
    length = WideCharToMultiByte(CP_UTF8, 0, text, length, utf8, sizeof utf8, NULL, NULL);
    snprintf(path, sizeof path, "%s.%s", prefix, i ? "password" : "plain");
    FILE *file = fopen(path, "wb");
    if (file) {
        fwrite(utf8, 1, length, file);
        fclose(file);
    }
}

static void save_positions(void) {
    char path[MAX_PATH];
    snprintf(path, sizeof path, "%s.positions", prefix);
    FILE *file = fopen(path, "wb");
    if (!file) return;
    for (int i = 0; i < 2; i++) {
        RECT rect;
        GetWindowRect(edits[i], &rect);
        fprintf(file, "%ld %ld\n", (rect.left + rect.right) / 2, (rect.top + rect.bottom) / 2);
    }
    fclose(file);
}

static LRESULT CALLBACK proc(HWND window, UINT message, WPARAM wparam, LPARAM lparam) {
    if (message == WM_COMMAND && HIWORD(wparam) == EN_CHANGE) save(LOWORD(wparam));
    // Like real apps, go back to the last field when the window gets the focus back.
    static HWND last;
    if (message == WM_COMMAND && HIWORD(wparam) == EN_SETFOCUS) last = (HWND)lparam;
    if (message == WM_SETFOCUS && last) {
        SetFocus(last);
        return 0;
    }
    if (message == WM_TIMER) save_positions();
    if (message == WM_DESTROY) PostQuitMessage(0);
    return DefWindowProcW(window, message, wparam, lparam);
}

static int type(const char *text) {
    for (; *text; text++) {
        WORD key = *text == '\n' ? VK_RETURN : VkKeyScanA(*text) & 0xff;
        for (int up = 0; up < 2; up++) {
            INPUT input = {.type = INPUT_KEYBOARD};
            input.ki.wVk = key;
            input.ki.wScan = MapVirtualKeyW(key, MAPVK_VK_TO_VSC);
            input.ki.dwFlags = up ? KEYEVENTF_KEYUP : 0;
            SendInput(1, &input, sizeof input);
            Sleep(20);
        }
    }
    return 0;
}

int main(int argc, char **argv) {
    if (argc > 2 && !strcmp(argv[1], "--type")) return type(argv[2]);
    prefix = argc > 1 ? argv[1] : "host";
    WNDCLASSW class = {.lpfnWndProc = proc, .hInstance = GetModuleHandleW(NULL), .lpszClassName = L"host"};
    class.hbrBackground = (HBRUSH)(COLOR_WINDOW + 1);
    class.hCursor = LoadCursorW(NULL, (LPCWSTR)IDC_ARROW);
    RegisterClassW(&class);
    HWND window = CreateWindowW(L"host", L"host", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 100, 100, 400, 180, NULL, NULL,
                                class.hInstance, NULL);
    for (INT_PTR i = 0; i < 2; i++) {
        DWORD style = WS_CHILD | WS_VISIBLE | WS_BORDER | ES_AUTOHSCROLL | (i ? ES_PASSWORD : 0);
        edits[i] = CreateWindowW(L"EDIT", L"", style, 10, 10 + 40 * (int)i, 360, 28, window, (HMENU)i,
                                 class.hInstance, NULL);
        save(i);
    }
    SetFocus(edits[0]);
    SetTimer(window, 1, 200, NULL);
    MSG message;
    while (GetMessageW(&message, NULL, 0, 0) > 0) {
        TranslateMessage(&message);
        DispatchMessageW(&message);
    }
    return 0;
}
