using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Text;
using System.Text.RegularExpressions;

namespace TrellisSetup
{
    // Only names compiled into the installer may be replaced. No operation
    // recursively deletes an installation, a backup or even a staging folder.
    internal static class Transaction
    {
        private const string Done = "committed";
        private const string Header = "Trellis update 1";
        private const string Old = "old-";
        private const string New = "new-";

        private static void WriteNew(string path, byte[] bytes)
        {
            using (var s = new FileStream(path, FileMode.CreateNew, FileAccess.Write, FileShare.None))
            {
                s.Write(bytes, 0, bytes.Length);
                s.Flush(true);
            }
        }

        private static string Fingerprint(string path)
        {
            Location.CheckEntry(path, false);
            return File.Exists(path) ? Payload.HashFile(path) : "-";
        }

        private static Dictionary<string, string[]> ReadPlan(string work)
        {
            var plan = Path.Combine(work, Location.PlanName);
            Location.CheckEntry(plan, false);
            Payload.Require(File.Exists(plan) && new FileInfo(plan).Length < 16384,
                "更新临时目录缺少有效的操作记录，已保留原文件。");
            string[] lines = File.ReadAllLines(plan);
            Payload.Require(lines.Length >= Build.Files.Length + 1 && lines.Length <= Build.Files.Length + 2 &&
                lines[0] == Header, "无法识别更新记录。");
            var result = new Dictionary<string, string[]>();
            foreach (string line in lines.Skip(1))
            {
                string[] fields = line.Split('\t');
                Payload.Require(fields.Length == 3 && (
                    (Build.Files.Contains(fields[0]) && Regex.IsMatch(fields[1], "^(-|[a-f0-9]{64})$") &&
                        Regex.IsMatch(fields[2], "^[a-f0-9]{64}$")) ||
                    (fields[0] == Legacy.Ui && Legacy.IsRetired(fields[1]) && fields[2] == "-")),
                    "更新文件记录无效。");
                result.Add(fields[0], fields);
            }
            Payload.Require(Build.Files.All(result.ContainsKey), "更新记录缺少程序文件。");
            return result;
        }

        internal static void ValidateWork(string work)
        {
            Location.CheckEntry(work, true);
            var plan = ReadPlan(work);
            var allowed = new HashSet<string> { Location.PlanName, Done };
            if (plan.ContainsKey(Legacy.Ui))
            {
                string parked = Path.Combine(work, Old + Legacy.Ui);
                allowed.Add(Old + Legacy.Ui);
                Payload.Require(!File.Exists(parked) || Fingerprint(parked) == plan[Legacy.Ui][1],
                    "旧版组件发生变化，已停止更新。");
            }
            foreach (var name in Build.Files)
            {
                allowed.Add(Old + name);
                allowed.Add(New + name);
            }
            foreach (string path in Directory.EnumerateFileSystemEntries(work))
            {
                Location.CheckEntry(path, false);
                Payload.Require(allowed.Contains(Path.GetFileName(path)), "更新目录中还有其他文件，已停止处理。");
            }
        }

        internal static string PreviousPath(string root, string name)
        {
            string work = Path.Combine(root, Location.WorkName);
            string old = Path.Combine(work, Old + name);
            if (!File.Exists(Path.Combine(work, Done)) && (File.Exists(old) || ReadPlan(work)[name][1] == "-"))
                return old;
            return Path.Combine(root, name);
        }

        private static void Cleanup(string work)
        {
            ValidateWork(work);
            if (ReadPlan(work).ContainsKey(Legacy.Ui)) File.Delete(Path.Combine(work, Old + Legacy.Ui));
            foreach (var name in Build.Files)
            {
                File.Delete(Path.Combine(work, Old + name));
                File.Delete(Path.Combine(work, New + name));
            }
            // Retire both markers together. A power loss after removing just
            // "committed" must never make a finished swap look uncommitted.
            string retired = Path.Combine(Path.GetDirectoryName(work), ".trellis-retired-" + Guid.NewGuid().ToString("N"));
            Directory.Move(work, retired);
            File.Delete(Path.Combine(retired, Done));
            File.Delete(Path.Combine(retired, Location.PlanName));
            Directory.Delete(retired, false);
        }

        // The durable plan exists before the first rename. A failed update
        // can be rolled back even if the installer was interrupted mid-file.
        internal static void Recover(string root)
        {
            string work = Path.Combine(root, Location.WorkName);
            ValidateWork(work);
            var plan = ReadPlan(work);
            bool committed = File.Exists(Path.Combine(work, Done));
            var restore = new List<string>();
            foreach (string name in plan.Keys.Reverse())
            {
                string target = Path.Combine(root, name);
                string old = Path.Combine(work, Old + name);
                string current = Fingerprint(target);
                string original = plan[name][1], incoming = plan[name][2];
                if (committed)
                {
                    Payload.Require(current == incoming, "已更新的文件有变化，请检查 " + name);
                    continue;
                }
                if (current == original) continue;
                Payload.Require(current == "-" || current == incoming, "文件在更新期间有变化，已保留备份。请检查 " + name);
                if (original != "-")
                    Payload.Require(Fingerprint(old) == original, "无法确认旧文件，已保留备份。请检查 " + name);
                restore.Add(name);
            }
            // Check the entire set before modifying any target. Keep the
            // journal in place until every file has returned to its old hash.
            foreach (string name in restore)
            {
                string target = Path.Combine(root, name);
                string old = Path.Combine(work, Old + name);
                string current = Fingerprint(target);
                Payload.Require(current == "-" || current == plan[name][2], "恢复期间文件被修改，请检查 " + name);
                if (current != "-") File.Delete(target);
                if (plan[name][1] != "-") File.Move(old, target);
            }
            foreach (string name in plan.Keys)
                Payload.Require(Fingerprint(Path.Combine(root, name)) == plan[name][committed ? 2 : 1],
                    "文件恢复校验失败，请检查 " + name);
            Cleanup(work);
        }

        private static void Backup(string root)
        {
            string data = Path.Combine(root, "data");
            Location.CheckEntry(data, true);
            if (!Directory.Exists(data)) return;
            string parent = Path.Combine(data, "backups");
            Location.CheckEntry(parent, true);
            string backup = Path.Combine(parent, "upgrade-" + DateTime.Now.ToString("yyyyMMdd-HHmmss") +
                "-" + Guid.NewGuid().ToString("N").Substring(0, 8));
            // With the old instances stopped, hold every DB and its journal
            // exclusively for the copy. SHM indexes are rebuilt by SQLite.
            var files = new Dictionary<string, FileStream>();
            try
            {
                var names = new[] { "desk.db", "trellis.db", "demo.db", "desk-demo.db" }
                    .SelectMany(db => new[] { db, db + "-wal", db + "-journal" })
                    .Concat(new[] { "history-review.json", "review-roots.json" });
                foreach (var name in names)
                {
                    string file = Path.Combine(data, name);
                    Location.CheckEntry(file, false);
                    if (File.Exists(file))
                        files.Add(name, new FileStream(file, FileMode.Open, FileAccess.Read, FileShare.None));
                }
                if (files.Count == 0) return;
                Directory.CreateDirectory(backup);
                foreach (var item in files)
                {
                    string dest = Path.Combine(backup, item.Key);
                    using (var output = new FileStream(dest, FileMode.CreateNew, FileAccess.Write, FileShare.None))
                    {
                        item.Value.CopyTo(output);
                        output.Flush(true);
                    }
                    item.Value.Position = 0;
                    Payload.Require(Payload.Hash(item.Value) == Payload.HashFile(dest), "备份校验失败，请检查磁盘空间。");
                }
            }
            finally
            {
                foreach (var input in files.Values) input.Dispose();
            }
        }

        internal static bool Current(Payload payload, Location target)
        {
            return !target.Pending && target.Installed == payload.Version &&
                Legacy.RetiredHash(target.Root) == null &&
                Build.Files.All(name => Fingerprint(Path.Combine(target.Root, name)) == payload.Digests[name]);
        }

        // The stop callback must authorize and stop only instances belonging
        // to this destination. UI and test policies stay outside the file code.
        internal static void Install(Payload payload, Location selected, Action stop, Action<string> progress)
        {
            string root = selected.Root;
            var target = new Location(root);
            Payload.Require(target.Installed == selected.Installed && target.Pending == selected.Pending,
                "安装位置已变化，请重新确认。");
            target.CheckVersion(payload.Version);
            if (target.Pending)
            {
                progress("恢复上次未完成的更新");
                stop();
                Recover(root);
                target = new Location(root);
                target.CheckVersion(payload.Version);
            }
            if (Current(payload, target)) return;

            progress("准备并校验程序文件");
            Directory.CreateDirectory(root);
            Location.LocalDirectory(root);
            string work = Path.Combine(root, Location.WorkName);
            string temp = Path.Combine(root, ".trellis-prepare-" + Guid.NewGuid().ToString("N"));
            var before = new Dictionary<string, string>();
            string retired = target.Installed == null ? null : Legacy.RetiredHash(root);
            Directory.CreateDirectory(temp);
            try
            {
                var lines = new List<string> { Header };
                foreach (string name in Build.Files)
                {
                    before[name] = Fingerprint(Path.Combine(root, name));
                    string fresh = Path.Combine(temp, New + name);
                    WriteNew(fresh, payload.Files[name]);
                    Payload.Require(Fingerprint(fresh) == payload.Digests[name], "程序文件校验失败。");
                    lines.Add(name + "\t" + before[name] + "\t" + payload.Digests[name]);
                }
                if (retired != null) lines.Add(Legacy.Ui + "\t" + retired + "\t-");
                WriteNew(Path.Combine(temp, Location.PlanName), Encoding.UTF8.GetBytes(String.Join("\n", lines)));
                Directory.Move(temp, work);
            }
            catch
            {
                if (Directory.Exists(temp))
                {
                    foreach (var name in Build.Files) File.Delete(Path.Combine(temp, New + name));
                    File.Delete(Path.Combine(temp, Location.PlanName));
                    Directory.Delete(temp, false);
                }
                throw;
            }

            try
            {
                if (target.Installed != null)
                {
                    progress("关闭所选目录的工作台和 Hub");
                    stop();
                    progress("备份原有数据库");
                    Backup(root);
                }
                progress("正在安装 Trellis " + Build.Version);
                if (retired != null)
                {
                    Payload.Require(Legacy.RetiredHash(root) == retired, "旧版组件已变化，停止更新。");
                    File.Move(Path.Combine(root, Legacy.Ui), Path.Combine(work, Old + Legacy.Ui));
                }
                foreach (string name in Build.Files)
                {
                    string dest = Path.Combine(root, name);
                    Payload.Require(Fingerprint(dest) == before[name], "安装目录发生变化，已停止升级。");
                    if (before[name] == payload.Digests[name]) continue;
                    if (before[name] != "-") File.Move(dest, Path.Combine(work, Old + name));
                    File.Move(Path.Combine(work, New + name), dest);
                }
                progress("核对已安装的版本");
                foreach (string name in Build.Files)
                    Payload.Require(Fingerprint(Path.Combine(root, name)) == payload.Digests[name], "安装后校验失败。");
                WriteNew(Path.Combine(work, Done), new byte[0]);
            }
            catch
            {
                Recover(root);
                throw;
            }
            Cleanup(work);
        }
    }
}
