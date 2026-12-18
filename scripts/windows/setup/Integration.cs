using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Runtime.InteropServices;
using System.Security.AccessControl;
using System.Threading;
using Microsoft.Win32;

namespace TrellisSetup
{
    internal static class Running
    {
        private static readonly int Session = Process.GetCurrentProcess().SessionId;
        private static readonly int Self = Process.GetCurrentProcess().Id;
        private static readonly string[] Names = { "hub-ui", "Trellis", "hubd" };

        private static string Image(Process p)
        {
            try
            {
                if (p.Id != Self && p.SessionId == Session && !p.HasExited)
                    return Path.GetFullPath(p.MainModule.FileName);
            }
            catch (Exception) { /* Process exited or belongs to another user. */ }
            return null;
        }

        internal static List<string> Images()
        {
            var paths = new List<string>();
            foreach (var name in Names)
            {
                foreach (var p in Process.GetProcessesByName(name))
                using (p)
                {
                    var file = Image(p);
                    if (file != null && Location.Same.Equals(Path.GetFileName(file), name + ".exe") &&
                        (name != "hub-ui" || Legacy.RetiredHash(Path.GetDirectoryName(file)) != null))
                        paths.Add(file);
                }
            }
            return paths;
        }

        internal static bool InDirectory(string root)
        {
            return Images().Any(file => Location.Same.Equals(root, Path.GetDirectoryName(file)));
        }

        internal static bool AnotherCopy(string root)
        {
            return Images().Any(file => !Location.Same.Equals(root, Path.GetDirectoryName(file)) &&
                (Location.Same.Equals(Path.GetFileName(file), "Trellis.exe") ||
                 Location.LooksInstalled(Path.GetDirectoryName(file))));
        }

        // Never stop by image name alone. Recheck the path on the same open
        // process before acting, and don't touch new processes started later.
        internal static void Stop(string root, Func<bool> confirmLegacy)
        {
            bool allowLegacy = false;
            foreach (var name in Names)
            {
                if (name == "hub-ui" && Legacy.RetiredHash(root) == null) continue;
                string expected = Path.Combine(root, name + ".exe");
                foreach (var p in Process.GetProcessesByName(name))
                using (p)
                {
                    if (!Location.Same.Equals(expected, Image(p))) continue;
                    try
                    {
                        using (var request = EventWaitHandle.OpenExisting(
                            @"Local\Trellis.UpgradeExit.v1." + p.Id, EventWaitHandleRights.Modify))
                        {
                            request.Set();
                            if (p.WaitForExit(10000)) continue;
                        }
                    }
                    catch (WaitHandleCannotBeOpenedException) { /* Older Trellis versions. */ }
                    if (p.HasExited) continue;
                    if (!allowLegacy)
                    {
                        if (!confirmLegacy()) throw new OperationCanceledException();
                        allowLegacy = true;
                    }
                    if (p.HasExited || !Location.Same.Equals(expected, Image(p))) continue;
                    p.Kill();
                    Payload.Require(p.WaitForExit(8000), "旧版还在运行，升级已暂停。");
                }
            }
            Payload.Require(!InDirectory(root), "所选目录有新的 Trellis 进程启动，请稍后重试。");
        }
    }

    internal static class Integration
    {
        private const string Settings = @"Software\PoyCoder\Trellis";
        private static string Folder(Environment.SpecialFolder name)
        {
            return Environment.GetFolderPath(name);
        }

        internal static string StandardPath
        {
            get { return Path.Combine(Folder(Environment.SpecialFolder.LocalApplicationData), "Programs", "Trellis"); }
        }

        internal static string Link(bool desktop)
        {
            return Path.Combine(Folder(desktop ? Environment.SpecialFolder.DesktopDirectory :
                Environment.SpecialFolder.Programs), "Trellis.lnk");
        }

        // Only inspect the standard link, without running it or its arguments.
        internal static string LinkTarget(string path, string createFor = null)
        {
            Location.CheckEntry(path, false);
            if (!File.Exists(path) && createFor == null) return null;
            bool create = !File.Exists(path);
            string temp = Path.Combine(Path.GetDirectoryName(path), ".Trellis-" + Guid.NewGuid().ToString("N") + ".lnk");
            dynamic shell = Activator.CreateInstance(Type.GetTypeFromProgID("WScript.Shell", true));
            dynamic link = null;
            try
            {
                link = shell.CreateShortcut(create ? temp : path);
                if (create)
                {
                    string exe = Path.Combine(createFor, "Trellis.exe");
                    link.TargetPath = exe;
                    link.WorkingDirectory = createFor;
                    link.IconLocation = exe + ",0";
                    link.Description = "Trellis · Agent 工作台";
                    link.Save();
                    File.Move(temp, path);
                }
                string target = link.TargetPath;
                if (!Location.Same.Equals(Path.GetFileName(target), "Trellis.exe")) return null;
                return Path.GetDirectoryName(target);
            }
            finally
            {
                if (link != null) Marshal.FinalReleaseComObject(link);
                Marshal.FinalReleaseComObject(shell);
                if (create && File.Exists(temp)) File.Delete(temp);
            }
        }

        internal static List<Location> Discover()
        {
            var candidates = Running.Images().Select(path => Path.GetDirectoryName(path)).ToList();
            try
            {
                using (var key = Registry.CurrentUser.OpenSubKey(Settings))
                    if (key != null) candidates.Add(key.GetValue("InstallDir") as string);
            }
            catch (Exception) { /* The other hints still work without the registry. */ }
            candidates.Add(StandardPath);
            foreach (var desktop in new[] { true, false })
                try { candidates.Add(LinkTarget(Link(desktop))); } catch (Exception) { }
            string here = Path.GetDirectoryName(System.Windows.Forms.Application.ExecutablePath);
            candidates.Add(here);
            return Location.Discover(candidates, new[] {
                here, Folder(Environment.SpecialFolder.DesktopDirectory),
                Path.Combine(Folder(Environment.SpecialFolder.UserProfile), "Downloads")
            });
        }

        internal static string Finish(string root, bool desktop, bool start)
        {
            var notes = new List<string>();
            try
            {
                using (var key = Registry.CurrentUser.CreateSubKey(Settings))
                    key.SetValue("InstallDir", root, RegistryValueKind.String);
            }
            catch (Exception) { notes.Add("未能记住安装位置，下次升级可手动选择该目录。"); }
            foreach (var dest in new[] { true, false })
            {
                if (dest ? !desktop : !start) continue;
                try
                {
                    if (!Location.Same.Equals(LinkTarget(Link(dest), root), root))
                        notes.Add((dest ? "桌面" : "开始菜单") + "已有其他同名快捷方式，已保留。");
                }
                catch (Exception)
                {
                    notes.Add("未能创建" + (dest ? "桌面" : "开始菜单") + "快捷方式，可在工作台的接入设置里重试。");
                }
            }
            return String.Join("\n", notes);
        }
    }
}
