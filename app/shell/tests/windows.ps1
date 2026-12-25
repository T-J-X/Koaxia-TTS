# [KafkaWindows], for the scripts that check the exe's windows. Whether one is on screen (what the player sees, not what the
# app thinks): a visible top-level window of the process with the window's title. (Not MainWindowHandle: the event loop's
# own helper window is a zero-size window Windows counts as visible.) Also which process has the window in front, how
# many windows of a process can be seen at all, and how many console windows the desktop shows.
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
using System.Text;
public static class KafkaWindows {
    delegate bool EnumProc(IntPtr hwnd, IntPtr lparam);
    [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc proc, IntPtr lparam);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr hwnd);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetWindowText(IntPtr hwnd, StringBuilder text, int max);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassName(IntPtr hwnd, StringBuilder name, int max);
    [DllImport("user32.dll")] static extern bool PostMessage(IntPtr hwnd, uint msg, IntPtr wparam, IntPtr lparam);
    [DllImport("user32.dll")] static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] static extern bool IsIconic(IntPtr hwnd);
    [DllImport("user32.dll")] static extern bool SetForegroundWindow(IntPtr hwnd);
    [DllImport("user32.dll")] static extern void keybd_event(byte key, byte scan, uint flags, UIntPtr extra);
    static IntPtr Find(uint pid, string title) {
        IntPtr found = IntPtr.Zero;
        EnumWindows((hwnd, lparam) => {
            uint owner;
            GetWindowThreadProcessId(hwnd, out owner);
            if (owner != pid || !IsWindowVisible(hwnd)) { return true; }
            var text = new StringBuilder(256);
            GetWindowText(hwnd, text, text.Capacity);
            if (text.ToString() == title) { found = hwnd; return false; }
            return true;
        }, IntPtr.Zero);
        return found;
    }
    public static bool Shown(uint pid, string title) { return Find(pid, title) != IntPtr.Zero; }
    // On screen and not only in the taskbar.
    public static bool Open(uint pid, string title) { IntPtr hwnd = Find(pid, title); return hwnd != IntPtr.Zero && !IsIconic(hwnd); }
    // The process whose window is in front; 0 when no window is.
    public static uint FrontPid() {
        uint pid = 0;
        IntPtr hwnd = GetForegroundWindow();
        if (hwnd != IntPtr.Zero) { GetWindowThreadProcessId(hwnd, out pid); }
        return pid;
    }
    // The window brought to the front, as the player's click on it does. (Windows lets a program do that after a key
    // press of its own: Alt, down and up, which no window acts on.)
    public static bool ToFront(uint pid, string title) {
        IntPtr hwnd = Find(pid, title);
        if (hwnd == IntPtr.Zero) { return false; }
        keybd_event(0x12, 0, 0, UIntPtr.Zero);
        keybd_event(0x12, 0, 2, UIntPtr.Zero);
        SetForegroundWindow(hwnd);
        return GetForegroundWindow() == hwnd;
    }
    // How many windows of a process can be seen, whatever their title. (A console window counts for the program in it
    // or for its console host, and not at all when Windows Terminal shows it: Consoles sees that one too.)
    public static int Visible(uint pid) {
        int count = 0;
        EnumWindows((hwnd, lparam) => {
            uint owner;
            GetWindowThreadProcessId(hwnd, out owner);
            if (owner == pid && IsWindowVisible(hwnd)) { count++; }
            return true;
        }, IntPtr.Zero);
        return count;
    }
    // How many console windows can be seen on the whole desktop, whoever started them and whichever program shows them:
    // the console host's own window, or Windows Terminal's. By the window's class, which no title or owner changes.
    public static int Consoles() {
        int count = 0;
        EnumWindows((hwnd, lparam) => {
            if (!IsWindowVisible(hwnd)) { return true; }
            var name = new StringBuilder(256);
            GetClassName(hwnd, name, name.Capacity);
            string kind = name.ToString();
            if (kind == "ConsoleWindowClass" || kind == "CASCADIA_HOSTING_WINDOW_CLASS") { count++; }
            return true;
        }, IntPtr.Zero);
        return count;
    }
    // What the X button and Alt+F4 send: WM_CLOSE.
    public static bool Close(uint pid, string title) {
        IntPtr hwnd = Find(pid, title);
        return hwnd != IntPtr.Zero && PostMessage(hwnd, 0x0010, IntPtr.Zero, IntPtr.Zero);
    }
}
'@
