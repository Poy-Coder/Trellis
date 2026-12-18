using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Text;
using System.Text.RegularExpressions;

namespace TrellisSetup
{
    internal sealed class Location
    {
        internal readonly string Root;
        internal readonly Version Installed;
        internal readonly bool Pending;
        internal readonly bool HasData;
        internal static readonly StringComparer Same = StringComparer.OrdinalIgnoreCase;
        private static readonly Regex Intro = new Regex(@"^Trellis (\d+\.\d+\.\d+)\s+·\s+Windows x64\s*$");
        internal const string WorkName = ".trellis-update";
        internal const string PlanName = "Trellis-update-v1.txt";

        internal Location(string path)
        {
            Root = LocalDirectory(path);
            for (var parent = new DirectoryInfo(Root); parent != null; parent = parent.Parent)
            {
                // Development builds locate data above the executable. They are
                // maintained by the source build, never by the public installer.
                Payload.Require(!File.Exists(Path.Combine(parent.FullName, "crates", "desk", "Cargo.toml")),
                    "这里是 Trellis 源码目录，请选择单独的安装目录。");
                if (parent.FullName != Root)
                    Payload.Require(!LooksInstalled(parent.FullName), "请直接选择旧版 Trellis.exe 所在的文件夹。");
            }
            if (!Directory.Exists(Root)) return;
            string work = Path.Combine(Root, WorkName);
            CheckEntry(work, true);
            Pending = Directory.Exists(work);
            if (Pending) Transaction.ValidateWork(work);
            foreach (var file in Build.Files) CheckEntry(Path.Combine(Root, file), false);
            var data = Path.Combine(Root, "data");
            CheckEntry(data, true);
            HasData = Directory.Exists(data);
            string intro = Path.Combine(Root, "START-HERE.txt");
            if (Pending) intro = Transaction.PreviousPath(Root, "START-HERE.txt");
            if (File.Exists(intro))
            {
                Payload.Require(new FileInfo(intro).Length < 256 * 1024, "旧版说明文件异常，请检查安装目录。");
                var match = Intro.Match(File.ReadLines(intro, Encoding.UTF8).FirstOrDefault() ?? "");
                Version version;
                Payload.Require(Version.TryParse(match.Groups[1].Value, out version), "没有识别到 Trellis 发行包版本。");
                Installed = version;
            }
            else
            {
                Installed = Legacy.Identify(Existing("Trellis.exe"), Existing("hubd.exe"));
            }
            if (Installed != null)
            {
                foreach (var name in new[] { "Trellis.exe", "hubd.exe", "WebView2Loader.dll" })
                {
                    var item = Existing(name);
                    CheckEntry(item, false);
                    if (name == "WebView2Loader.dll" && !File.Exists(item)) continue;
                    Payload.Require(IsExecutable(item), "旧版程序文件不完整，请检查所选目录。");
                }
            }
            else if (!Pending)
            {
                Payload.Require(Directory.EnumerateFileSystemEntries(Root).All(AbandonedStage),
                    "这个文件夹已有其他内容。请选择包含旧版 Trellis.exe 的文件夹或一个空文件夹。");
            }
        }

        private string Existing(string name)
        {
            return Pending ? Transaction.PreviousPath(Root, name) : Path.Combine(Root, name);
        }

        // Power loss before the first rename may leave just a staging folder
        // in a fresh destination. Never delete it or other unknown contents.
        private static bool AbandonedStage(string path)
        {
            if (!Regex.IsMatch(Path.GetFileName(path), @"^\.trellis-(prepare|retired)-[0-9a-f]{32}$")) return false;
            CheckEntry(path, true);
            return Directory.EnumerateFileSystemEntries(path).All(entry => {
                CheckEntry(entry, false);
                string name = Path.GetFileName(entry);
                return name == PlanName || name == "committed" || Build.Files.Any(file => name == "new-" + file);
            });
        }

        internal static bool LooksInstalled(string dir)
        {
            return (File.Exists(Path.Combine(dir, "START-HERE.txt")) ||
                    File.Exists(Path.Combine(dir, "WebView2Loader.dll"))) &&
                   File.Exists(Path.Combine(dir, "Trellis.exe")) &&
                   File.Exists(Path.Combine(dir, "hubd.exe"));
        }

        internal static bool IsExecutable(string path)
        {
            if (!File.Exists(path)) return false;
            using (var s = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete))
            using (var r = new BinaryReader(s))
            {
                if (s.Length < 128 || r.ReadUInt16() != 0x5a4d) return false;
                s.Position = 60;
                var pe = r.ReadUInt32();
                if (pe < 64 || pe > s.Length - 6) return false;
                s.Position = pe;
                return r.ReadUInt32() == 0x4550 && r.ReadUInt16() == 0x8664;
            }
        }

        internal static string LocalDirectory(string path)
        {
            Payload.Require(!String.IsNullOrWhiteSpace(path) && Regex.IsMatch(path, @"^[A-Za-z]:[\\/]")
                && path.IndexOf(':', 2) == -1 && !path.Split('\\', '/').Any(s => s.EndsWith(".") || s.EndsWith(" ")),
                "请选择本机的绝对目录。");
            string full = Path.GetFullPath(path).TrimEnd('\\');
            // Framework file APIs need room for the longest staged filename.
            int staging = @"\.trellis-prepare-".Length + 32 + @"\new-".Length + Build.Files.Max(n => n.Length);
            Payload.Require(full.Length > 3 && full.Length + staging < 260,
                "请选择路径较短的独立文件夹，预留升级备份所需的路径长度。");
            var dir = new DirectoryInfo(full);
            var drive = new DriveInfo(dir.Root.FullName);
            Payload.Require(drive.DriveType == DriveType.Fixed || drive.DriveType == DriveType.Removable,
                "请选择本地磁盘上的独立文件夹。");
            for (var current = dir; current.Parent != null; current = current.Parent)
                CheckEntry(current.FullName, true);
            return full;
        }

        // File.Exists returns false for some inaccessible and dangling links.
        // Only an ordinary missing entry is a safe destination for a new file.
        internal static void CheckEntry(string path, bool directory)
        {
            FileAttributes attr;
            try { attr = File.GetAttributes(path); }
            catch (FileNotFoundException) { return; }
            catch (DirectoryNotFoundException) { return; }
            Payload.Require((attr & FileAttributes.ReparsePoint) == 0 &&
                ((attr & FileAttributes.Directory) != 0) == directory,
                "检测到链接或文件类型冲突，无法安全升级。请检查 " + Path.GetFileName(path));
        }

        internal void CheckVersion(Version version)
        {
            Payload.Require(Installed == null || Installed <= version,
                "这里已安装更高版本 " + Installed + "，无法降级。请下载最新版安装程序。");
        }

        internal static List<Location> Discover(IEnumerable<string> candidates, IEnumerable<string> parents)
        {
            var paths = new List<string>(candidates);
            foreach (var parent in parents.Where(s => !String.IsNullOrEmpty(s)).Distinct(Same))
            {
                try
                {
                    var root = LocalDirectory(parent);
                    foreach (var directory in Directory.EnumerateDirectories(root, "Trellis*").Take(48))
                    {
                        string name = Path.GetFileName(directory);
                        if (!Regex.IsMatch(name, @"^Trellis(?:-v\d+\.\d+\.\d+-windows-x64)?(?: \(\d+\))?$",
                                RegexOptions.IgnoreCase)) continue;
                        paths.Add(directory);
                        // Explorer's "Extract All" can add another directory.
                        paths.Add(Path.Combine(directory, Regex.Replace(name, @" \(\d+\)$", "")));
                    }
                }
                catch (Exception) { /* A redirected or unavailable folder is optional. */ }
            }
            var seen = new HashSet<string>(Same);
            var found = new List<Location>();
            foreach (var path in paths)
            {
                if (String.IsNullOrWhiteSpace(path) || !seen.Add(path.TrimEnd('\\'))) continue;
                try
                {
                    var candidate = new Location(path);
                    if ((candidate.Installed != null || candidate.Pending) &&
                        !found.Any(item => Same.Equals(candidate.Root, item.Root))) found.Add(candidate);
                }
                catch (Exception) { /* Unrecognized folders must not become targets. */ }
            }
            // Prefer actual workspaces over freshly extracted, unused copies.
            return found.OrderByDescending(item => item.HasData).ToList();
        }
    }
}
