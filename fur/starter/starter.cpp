// SPDX-License-Identifier: GPL-3.0-or-later
// The three programs to click in a Stand-In release. Each only starts a script that lies next to it, without a black window:
// 1 the installer of the avatar mod, 2 Stand-In itself, 3 the collector of logs. Nothing is downloaded or changed here.
#include <windows.h>
#include <string>
#ifndef WHAT
#error WHAT is 1, 2 or 3
#endif
static const wchar_t* const kScript = WHAT == 2 ? L"Stand-In\\launch.ps1" : L"Avatar mod\\setup.ps1";
static const wchar_t* const kMore = WHAT == 3 ? L" -Do report" : L"";

static int say(const wchar_t* text, UINT icon) { return MessageBoxW(nullptr, text, L"Stand-In", MB_OK | icon | MB_SETFOREGROUND); }

int WINAPI wWinMain(HINSTANCE, HINSTANCE, PWSTR, int) {
    std::wstring here(32768, L'\0');
    here.resize(GetModuleFileNameW(nullptr, here.data(), DWORD(here.size())));
    here.resize(here.find_last_of(L'\\') + 1);
    const std::wstring script = here + kScript;
    if (GetFileAttributesW(script.c_str()) == INVALID_FILE_ATTRIBUTES)
        return say(L"Unpack the whole zip first, then start this program from the unpacked folder.", MB_ICONINFORMATION), 1;
    wchar_t system[MAX_PATH]{};
    if (!GetSystemDirectoryW(system, MAX_PATH)) return 1;
    const std::wstring shell = std::wstring(system) + L"\\WindowsPowerShell\\v1.0\\powershell.exe";
    std::wstring line = L"\"" + shell + L"\" -NoProfile -ExecutionPolicy Bypass -STA -WindowStyle Hidden -File \"" + script + L"\"" + kMore;
    STARTUPINFOW s{sizeof s};
    PROCESS_INFORMATION p{};
    if (!CreateProcessW(shell.c_str(), line.data(), nullptr, nullptr, FALSE, CREATE_NO_WINDOW, nullptr, here.c_str(), &s, &p))
        return say(L"Windows didn't let the program start. An antivirus may have stopped it.", MB_ICONWARNING), 1;
    DWORD code = 0;
    if (WHAT == 3) { // the others show a window of their own
        WaitForSingleObject(p.hProcess, INFINITE);
        GetExitCodeProcess(p.hProcess, &code);
        if (code) say(L"The logs couldn't be collected.", MB_ICONWARNING);
        else say(L"The report is on your desktop now. Nothing was sent anywhere.\n\nHave a look inside, then attach it to an issue on the project's GitHub page.", MB_ICONINFORMATION);
    }
    CloseHandle(p.hThread);
    CloseHandle(p.hProcess);
    return int(code);
}
