using System;
using System.Collections.Generic;
using System.Globalization;
using System.IO;
using System.Linq;
using System.Text;
using System.Text.RegularExpressions;

namespace TrellisSetup
{
    internal sealed class UpgradeBackup
    {
        private const int Keep = 3;
        private const string Marker = "Trellis-backup-v1.txt";
        private static readonly string[] Files = new[] { "desk.db", "trellis.db", "demo.db", "desk-demo.db" }
            .SelectMany(db => new[] { db, db + "-wal", db + "-journal" })
            .Concat(new[] { "history-review.json", "review-roots.json" }).ToArray();

        private readonly string Folder;
        private readonly Dictionary<string, string> Hashes = new Dictionary<string, string>();

        private UpgradeBackup(string parent)
        {
            Folder = Path.Combine(parent, "upgrade-" +
                DateTime.Now.ToString("yyyyMMdd-HHmmss", CultureInfo.InvariantCulture) +
                "-" + Guid.NewGuid().ToString("N").Substring(0, 8));
            Location.CheckEntry(Folder, true);
            Payload.Require(!Directory.Exists(Folder), "备份目录已存在，请重试。");
            Directory.CreateDirectory(Folder);
        }

        internal static UpgradeBackup Create(string root)
        {
            string data = Path.Combine(root, "data");
            Location.CheckEntry(data, true);
            if (!Directory.Exists(data)) return null;
            string parent = Path.Combine(data, "backups");
            Location.CheckEntry(parent, true);
            // With the old instances stopped, hold every DB and its journal
            // exclusively for the copy. SHM indexes are rebuilt by SQLite.
            var files = new Dictionary<string, FileStream>();
            try
            {
                foreach (var name in Files)
                {
                    string file = Path.Combine(data, name);
                    Location.CheckEntry(file, false);
                    if (File.Exists(file))
                        files.Add(name, new FileStream(file, FileMode.Open, FileAccess.Read, FileShare.None));
                }
                if (files.Count == 0) return null;
                var backup = new UpgradeBackup(parent);
                foreach (var item in files)
                {
                    string dest = Path.Combine(backup.Folder, item.Key);
                    using (var output = new FileStream(dest, FileMode.CreateNew, FileAccess.Write, FileShare.None))
                    {
                        item.Value.CopyTo(output);
                        output.Flush(true);
                    }
                    item.Value.Position = 0;
                    string hash = Payload.Hash(item.Value);
                    Payload.Require(hash == Payload.HashFile(dest), "备份校验失败，请检查磁盘空间。");
                    backup.Hashes.Add(item.Key, hash);
                }
                return backup;
            }
            finally
            {
                foreach (var input in files.Values) input.Dispose();
            }
        }

        // Bind the receipt to the original directory and the exact set of files.
        // Never use a path read from a receipt as a deletion target.
        private static byte[] Receipt(string folder, Dictionary<string, string> hashes)
        {
            return Encoding.UTF8.GetBytes("Trellis backup 1\n" + Path.GetFileName(folder) + "\n" +
                String.Join("\n", Files.Where(hashes.ContainsKey).Select(n => n + "\t" + hashes[n])));
        }

        private static void Optional(Action action)
        {
            // Retention runs after the update is committed. A locked backup,
            // unavailable drive or unexpected link must not fail the installation.
            try { action(); }
            catch (IOException) { }
            catch (InvalidDataException) { }
            catch (UnauthorizedAccessException) { }
            catch (System.Security.SecurityException) { }
        }

        private static bool Verified(string folder, out string[] names)
        {
            names = null;
            Location.CheckEntry(folder, true);
            string marker = Path.Combine(folder, Marker);
            Location.CheckEntry(marker, false);
            byte[] receipt;
            using (var reader = new BinaryReader(File.Open(marker, FileMode.Open, FileAccess.Read, FileShare.None)))
            {
                if (reader.BaseStream.Length > 2048) return false;
                receipt = reader.ReadBytes((int)reader.BaseStream.Length);
            }
            var hashes = new Dictionary<string, string>();
            foreach (string path in Directory.EnumerateFileSystemEntries(folder))
            {
                Location.CheckEntry(path, false);
                if ((File.GetAttributes(path) & FileAttributes.ReadOnly) != 0) return false;
                string name = Path.GetFileName(path);
                if (name == Marker) continue;
                if (!Files.Contains(name)) return false;
                using (var input = File.Open(path, FileMode.Open, FileAccess.Read, FileShare.None))
                    hashes.Add(name, Payload.Hash(input));
            }
            if (hashes.Count == 0 || !receipt.SequenceEqual(Receipt(folder, hashes))) return false;
            names = hashes.Keys.ToArray();
            return true;
        }

        internal void Commit()
        {
            Optional(() => {
                string parent = Path.GetDirectoryName(Folder);
                Location.CheckEntry(Path.GetDirectoryName(parent), true);
                Location.CheckEntry(parent, true);
                Location.CheckEntry(Folder, true);
                string marker = Path.Combine(Folder, Marker);
                using (var output = new FileStream(marker, FileMode.CreateNew, FileAccess.Write, FileShare.None))
                {
                    byte[] bytes = Receipt(Folder, Hashes);
                    output.Write(bytes, 0, bytes.Length);
                    output.Flush(true);
                }

                Prune(parent);
            });
        }

        private void Prune(string parent)
        {
            // Pin this upgrade even if the system clock moved backwards.
            var older = new Dictionary<string, DateTime>();
            foreach (string path in Directory.EnumerateDirectories(parent, "upgrade-*"))
            {
                if (Location.Same.Equals(path, Folder) ||
                    !Regex.IsMatch(Path.GetFileName(path), @"^upgrade-[0-9]{8}-[0-9]{6}-[0-9a-f]{8}\z")) continue;
                Optional(() => {
                    Location.CheckEntry(path, true);
                    string receipt = Path.Combine(path, Marker);
                    Location.CheckEntry(receipt, false);
                    if (File.Exists(receipt)) older.Add(path, File.GetLastWriteTimeUtc(receipt));
                });
            }
            if (older.Count < Keep) return;
            int retained = 1;
            foreach (var item in older.OrderByDescending(p => p.Value).ThenByDescending(p => p.Key, StringComparer.Ordinal))
            {
                string path = item.Key;
                Optional(() => {
                    string[] names;
                    if (!Verified(path, out names)) return;
                    if (++retained <= Keep) return;
                    Location.CheckEntry(Path.GetDirectoryName(parent), true);
                    Location.CheckEntry(parent, true);
                    Location.CheckEntry(path, true);
                    foreach (string name in names) File.Delete(Path.Combine(path, name));
                    File.Delete(Path.Combine(path, Marker));
                    Directory.Delete(path, false);
                });
            }
        }
    }
}
