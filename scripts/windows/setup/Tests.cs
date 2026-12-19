// Compiled only by smoke_setup.py, not into the distributed installer.
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Drawing;
using System.IO;
using System.Linq;
using System.Net;
using System.Net.Sockets;
using System.Threading;
using System.Windows.Forms;

namespace TrellisSetup
{
    internal static class Tests
    {
        private static Payload contents;
        private static string root;
        private static string Join(string name) { return Path.Combine(root, name); }
        private static void Assert(bool ok, string reason)
        {
            if (!ok) throw new Exception(reason);
        }

        private static void Reject<T>(Action action) where T : Exception
        {
            try { action(); }
            catch (T) { return; }
            throw new Exception("Expected " + typeof(T).Name);
        }

        private static void Install(string target)
        {
            Transaction.Install(contents, new Location(target), () => { }, s => { });
            Assert(Transaction.Current(contents, new Location(target)), "installed file mismatch");
        }

        private static Process StartHub(string directory)
        {
            var listener = new TcpListener(IPAddress.Loopback, 0);
            listener.Start();
            int port = ((IPEndPoint)listener.LocalEndpoint).Port;
            listener.Stop();
            var info = new ProcessStartInfo(Path.Combine(directory, "hubd.exe"),
                "--demo --port " + port + " --data-dir \"" + Path.Combine(directory, "data") + "\"") {
                UseShellExecute = false, CreateNoWindow = true, WorkingDirectory = directory
            };
            var child = Process.Start(info);
            for (int i = 0; i < 150; ++i)
            {
                if (child.HasExited) throw new Exception("test Hub stopped");
                try
                {
                    var request = WebRequest.Create("http://127.0.0.1:" + port + "/api/health");
                    request.Proxy = null;
                    request.Timeout = 1000;
                    using (var response = request.GetResponse())
                    using (var reader = new StreamReader(response.GetResponseStream()))
                    {
                        Assert(reader.ReadToEnd().Contains("\"demo\":true"), "expected isolated demo Hub");
                        return child;
                    }
                }
                catch (WebException) { Thread.Sleep(100); }
            }
            StopTestHub(child);
            throw new Exception("test Hub not ready");
        }

        private static void StopTestHub(Process child)
        {
            if (child == null) return;
            if (!child.HasExited) { child.Kill(); child.WaitForExit(5000); }
            child.Dispose();
        }

        private static void Screenshot(string name, List<Location> locations, string standard = null)
        {
            using (var form = new SetupWindow(contents, locations, standard ?? Join("Trellis")))
            {
                form.ShowInTaskbar = false;
                form.Opacity = 0;
                form.Show();
                Application.DoEvents();
                using (var image = new Bitmap(form.Width, form.Height))
                {
                    form.DrawToBitmap(image, new Rectangle(Point.Empty, image.Size));
                    image.Save(Join(name + ".png"), System.Drawing.Imaging.ImageFormat.Png);
                }
                form.Close();
            }
        }

        private static void ClickUpgrade(string other)
        {
            string path = Join("安装窗口升级");
            Install(path);
            File.WriteAllText(Path.Combine(path, "START-HERE.txt"), "Trellis 0.0.1  ·  Windows x64");
            string updated = null;
            var choices = new List<Location> { new Location(other), new Location(path) };
            // Exercise the real primary button and async transaction. Replace
            // only the registry, shell integration and live desktop launch.
            using (var form = new SetupWindow(contents, choices, Join("Trellis"), item => updated = item.Root))
            {
                form.ShowInTaskbar = false;
                form.Opacity = 0;
                form.Show();
                Application.DoEvents();
                var button = (Button)form.AcceptButton;
                Assert(!button.Enabled, "multiple locations require a choice");
                form.Controls.OfType<ComboBox>().Single().SelectedIndex = 1;
                Assert(button.Enabled && button.Text == "升级并打开", "wrong primary action");
                form.Controls.OfType<CheckBox>().Single(box => box.Text == "完成后打开工作台").Checked = false;
                Assert(button.Text == "立即升级", "launch checkbox ignored");
                button.PerformClick();
                var time = Stopwatch.StartNew();
                while (updated == null && time.ElapsedMilliseconds < 15000)
                {
                    Application.DoEvents();
                    Thread.Sleep(10);
                }
                Assert(updated == path && Transaction.Current(contents, new Location(path)), "wrong target from UI");
                Assert(Transaction.Current(contents, new Location(other)), "other copy changed");
                Console.WriteLine("PASS actual upgrade button and multiple-install selection");
            }
        }

        private static Dictionary<string, string> Snapshot(string path)
        {
            return Build.Files.ToDictionary(name => name, name => Payload.HashFile(Path.Combine(path, name)));
        }

        private static void CheckPrevious(string path, Dictionary<string, string> previous)
        {
            foreach (var pair in previous)
                Assert(Payload.HashFile(Path.Combine(path, pair.Key)) == pair.Value, "original not restored " + pair.Key);
            Assert(!Directory.Exists(Path.Combine(path, Location.WorkName)), "remaining transaction directory");
        }

        private static void Legacy(string path, string other, bool legacyHub)
        {
            var previous = Snapshot(path);
            var place = new Location(path);
            Assert(place.Installed < contents.Version, "fixture is not older");
            Console.WriteLine("Testing in-place upgrade " + place.Installed + " -> " + contents.Version);
            string db = Path.Combine(path, "data", "desk.db");
            var userHash = Payload.HashFile(db);
            var custom = Path.Combine(path, "保留我的文件.txt");
            File.WriteAllText(custom, "personal");
            var link = Join("桌面快捷方式.lnk");
            Assert(Location.Same.Equals(Integration.LinkTarget(link, path), path), "shortcut target");
            var lnkHash = Payload.HashFile(link);
            Assert(Location.Same.Equals(Integration.LinkTarget(link, other), path), "shortcut overwritten");
            var discovery = Location.Discover(new[] { path, other, path }, new[] { root });
            Assert(discovery.Count(x => Location.Same.Equals(path, x.Root)) == 1, "duplicate installation");
            Assert(discovery[0].Root == path, "workspace priority");
            Screenshot("upgrade", new List<Location> { place });
            Screenshot("multiple", discovery);

            using (File.Open(db, FileMode.Open, FileAccess.Read, FileShare.Read))
                Reject<IOException>(() => Install(path));
            CheckPrevious(path, previous);
            string intro = Path.Combine(path, "START-HERE.txt");
            using (File.Open(intro, FileMode.Open, FileAccess.Read, FileShare.Read))
                Reject<IOException>(() => Install(path));
            CheckPrevious(path, previous);
            Reject<IOException>(() => Transaction.Install(contents, place, () => { }, stage => {
                if (stage == "核对已安装的版本") throw new IOException("simulated install failure");
            }));
            CheckPrevious(path, previous);
            Console.WriteLine("PASS locked database, locked executable set and complete rollback");

            using (var crash = Process.Start(new ProcessStartInfo(Application.ExecutablePath,
                "\"" + root + "\" interrupt") { UseShellExecute = false, CreateNoWindow = true }))
            {
                Assert(crash.WaitForExit(20000) && crash.ExitCode == 93, "child failed to simulate power loss");
            }
            Assert(new Location(path).Pending, "lost interrupted transaction");
            var changed = Path.Combine(path, "LICENSE");
            var expected = File.ReadAllBytes(changed);
            File.WriteAllText(changed, "unexpected change after interruption");
            var interrupted = Snapshot(path);
            Reject<InvalidDataException>(() => Transaction.Recover(path));
            foreach (var pair in interrupted)
                Assert(Payload.HashFile(Path.Combine(path, pair.Key)) == pair.Value, "partial recovery despite conflict");
            File.WriteAllBytes(changed, expected);
            Transaction.Recover(path);
            CheckPrevious(path, previous);
            Console.WriteLine("PASS interrupted swap recovered from journal");

            Process first = null, second = null;
            try
            {
                first = StartHub(path);
                second = StartHub(other);
                Assert(Running.InDirectory(path) && Running.InDirectory(other), "cannot find fixture processes");
                Reject<OperationCanceledException>(() => Transaction.Install(contents, place, () => {
                    if (legacyHub && place.Installed <= new Version("0.12.0"))
                        Running.Stop(path, () => false);
                    throw new OperationCanceledException();
                }, s => { }));
                Assert(!first.HasExited && !second.HasExited, "cancel affected a running instance");
                CheckPrevious(path, previous);
                Transaction.Install(contents, place, () => Running.Stop(path, () => true), s => { });
                Assert(first.HasExited && !second.HasExited, "stopped the wrong process");
            }
            finally
            {
                StopTestHub(first);
                StopTestHub(second);
            }
            Assert(Transaction.Current(contents, new Location(path)), "incomplete upgrade");
            Assert(!Directory.Exists(Path.Combine(path, Location.WorkName)), "temporary files remained");
            Assert(File.ReadAllText(custom) == "personal" && Payload.HashFile(db) == userHash, "user data changed");
            Assert(Payload.HashFile(link) == lnkHash, "shortcut content changed");
            Assert(Directory.GetDirectories(Path.Combine(path, "data", "backups"))
                .Any(folder => File.Exists(Path.Combine(folder, "desk.db")) &&
                    Payload.HashFile(Path.Combine(folder, "desk.db")) == userHash &&
                    File.Exists(Path.Combine(folder, "history-review.json")) &&
                    File.Exists(Path.Combine(folder, "review-roots.json")) &&
                    File.Exists(Path.Combine(folder, "demo.db"))), "missing database or review backup");
            Console.WriteLine("PASS cancel, only selected Hub stopped, real in-place upgrade, data, backup and shortcut retained");
            Process reopened = null;
            try
            {
                reopened = StartHub(path);
                Running.Stop(path, () => true);
                Assert(reopened.HasExited, "restarted Hub is still running");
                Console.WriteLine("PASS upgraded Hub reopened the original database");
            }
            finally { StopTestHub(reopened); }
        }

        private static void BackupRetention()
        {
            string path = Join("升级备份");
            Install(path);
            string data = Path.Combine(path, "data");
            string parent = Path.Combine(data, "backups");
            string db = Path.Combine(data, "desk.db");
            string intro = Path.Combine(path, "START-HERE.txt");
            string legacy = Path.Combine(parent, "upgrade-20200101-010101-1234abcd");
            Directory.CreateDirectory(legacy);
            File.WriteAllText(Path.Combine(legacy, "desk.db"), "manual");
            File.WriteAllText(Path.Combine(data, "desk.db-wal"), "wal");
            File.WriteAllText(Path.Combine(data, "review-roots.json"), "[]");

            Func<string, string> upgrade = value => {
                File.WriteAllText(intro, "Trellis 0.0.1  ·  Windows x64");
                File.WriteAllText(db, value);
                var before = Directory.GetDirectories(parent);
                Install(path);
                string folder = Directory.GetDirectories(parent).Except(before).Single();
                Assert(File.ReadAllText(Path.Combine(folder, "desk.db")) == value &&
                    File.ReadAllText(Path.Combine(folder, "desk.db-wal")) == "wal", "backup content");
                return folder;
            };
            var first = upgrade("one");
            var second = upgrade("two");
            var third = upgrade("three");
            Assert(Directory.GetDirectories(parent).Length == 4, "early pruning");
            Install(path);
            Assert(Directory.GetDirectories(parent).Length == 4, "no-op repair made another backup");

            File.WriteAllText(intro, "Trellis 0.0.1  ·  Windows x64");
            var prior = Directory.GetDirectories(parent);
            Reject<IOException>(() => Transaction.Install(contents, new Location(path), () => { }, stage => {
                if (stage == "核对已安装的版本") throw new IOException("failed after backup");
            }));
            string failed = Directory.GetDirectories(parent).Except(prior).Single();
            Assert(prior.All(Directory.Exists), "failed upgrade pruned usable backups");
            var fourth = upgrade("four");
            Assert(!Directory.Exists(first) && Directory.Exists(second) && Directory.Exists(third) &&
                Directory.Exists(fourth) && Directory.Exists(failed), "wrong retention after rollback");

            File.WriteAllText(Path.Combine(second, "desk.db"), "edited");
            File.WriteAllText(Path.Combine(third, "personal.txt"), "keep");
            var renamed = Path.Combine(parent, "upgrade-20200101-000000-aaaaaaaa");
            Directory.Move(fourth, renamed);
            var fifth = upgrade("five");
            var sixth = upgrade("six");
            var seventh = upgrade("seven");
            using (File.Open(Path.Combine(fifth, "review-roots.json"), FileMode.Open, FileAccess.Read, FileShare.None))
                upgrade("eight");
            Assert(File.ReadAllText(Path.Combine(fifth, "desk.db")) == "five", "partial cleanup of locked backup");
            upgrade("nine");
            Assert(!Directory.Exists(fifth) && !Directory.Exists(sixth) && Directory.Exists(seventh),
                "expired backups not retried after unlock");
            Directory.CreateDirectory(Path.Combine(seventh, "notes"));
            var damaged = upgrade("ten");
            File.WriteAllText(Path.Combine(damaged, "Trellis-backup-v1.txt"), "incomplete");
            var incomplete = upgrade("eleven");
            File.Delete(Path.Combine(incomplete, "desk.db-wal"));
            upgrade("twelve");
            upgrade("thirteen");
            upgrade("fourteen");
            Assert(File.Exists(Path.Combine(seventh, "desk.db")) &&
                File.Exists(Path.Combine(damaged, "desk.db")) &&
                File.Exists(Path.Combine(incomplete, "desk.db")), "partial or altered backup pruned");
            Assert(File.ReadAllText(Path.Combine(second, "desk.db")) == "edited" &&
                File.ReadAllText(Path.Combine(third, "personal.txt")) == "keep" &&
                File.ReadAllText(Path.Combine(third, "desk.db")) == "three" &&
                File.ReadAllText(Path.Combine(renamed, "desk.db")) == "four" &&
                File.ReadAllText(Path.Combine(legacy, "desk.db")) == "manual" &&
                Directory.Exists(failed), "unmanaged or modified backup touched");
            Console.WriteLine("PASS last three verified backups, rollback, locked, modified, renamed and legacy folders");
        }

        private static void Historical(string target)
        {
            var version = new Version(Path.GetFileName(target).Substring("portable-".Length));
            Assert(new Location(target).Installed == version, "unrecognized original ZIP " + version);
            string ui = Path.Combine(target, "hub-ui.exe");
            bool official = File.Exists(ui);
            if (!official) File.WriteAllText(ui, "personal");
            string original = Payload.HashFile(ui);
            var before = Snapshot(target);
            Reject<IOException>(() => Transaction.Install(contents, new Location(target), () => { }, stage => {
                if (stage == "核对已安装的版本") throw new IOException("simulated interrupted historical upgrade");
            }));
            CheckPrevious(target, before);
            Assert(Payload.HashFile(ui) == original, "legacy UI lost during rollback");
            var intro = Path.Combine(target, "START-HERE.txt");
            File.Move(intro, Join("original-" + version + ".txt"));
            Assert(new Location(target).Installed == version, "stripped ZIP pair not identified");
            Install(target);
            Assert(official ? !File.Exists(ui) : Payload.HashFile(ui) == original, "retired an unknown component");
            Console.WriteLine("PASS portable " + version + " -> " + contents.Version +
                ", rollback, missing notes, " + (official ? "retired official hub-ui" : "kept unrelated hub-ui"));
        }

        [STAThread]
        internal static int Main(string[] args)
        {
            try
            {
                root = args[0];
                contents = Payload.Read();
                string old = Join("old");
                if (args.Length > 1 && args[1] == "interrupt")
                {
                    Transaction.Install(contents, new Location(old), () => { }, s => {
                        if (s == "核对已安装的版本") Environment.Exit(93);
                    });
                    return 2;
                }
                Application.EnableVisualStyles();
                Application.SetCompatibleTextRenderingDefault(false);
                BackupRetention();
                foreach (string path in Directory.GetDirectories(root, "portable-*")) Historical(path);
                Screenshot("fresh", new List<Location>());
                string other = Join("另一份 安装");
                var abandoned = Path.Combine(other, ".trellis-prepare-" + Guid.NewGuid().ToString("N"));
                Directory.CreateDirectory(abandoned);
                File.WriteAllText(Path.Combine(abandoned, "new-LICENSE"), "interrupted");
                Install(other);
                Assert(File.Exists(Path.Combine(abandoned, "new-LICENSE")), "deleted unowned file");
                Transaction.Install(contents, new Location(other), () => { throw new Exception("same version stopped"); }, s => { });
                File.WriteAllText(Path.Combine(other, "LICENSE"), "fixture");
                Install(other);
                ClickUpgrade(other);
                var unrelated = Join("unrelated");
                Directory.CreateDirectory(unrelated);
                File.WriteAllText(Path.Combine(unrelated, "Trellis.exe"), "unrelated");
                Reject<InvalidDataException>(() => Install(unrelated));
                Screenshot("occupied", new List<Location>(), unrelated);
                Reject<InvalidDataException>(() => new Location(Path.Combine(other, "nested", "..")));
                Reject<InvalidDataException>(() => Install(Path.Combine(other, "nested")));
                Reject<InvalidDataException>(() => new Location(other).CheckVersion(new Version("0.0.1")));
                Assert(File.ReadAllText(Path.Combine(unrelated, "Trellis.exe")) == "unrelated", "overwrote non-Trellis file");
                Console.WriteLine("PASS fresh install, idempotent repair, unrelated files, nested path and downgrade blocked");
                Legacy(old, other, args.Length > 1 && args[1] == "legacy");
                if (File.Exists(Join("updated-hub.exe")))
                {
                    File.Copy(Join("updated-hub.exe"), Path.Combine(other, "hubd.exe"), true);
                    Process child = null;
                    try
                    {
                        child = StartHub(other);
                        Running.Stop(other, () => { throw new Exception("graceful signal not recognized"); });
                        Assert(child.HasExited && child.ExitCode == 0, "new Hub did not shut down cleanly");
                        Console.WriteLine("PASS cooperative exit of matching Hub");
                    }
                    finally { StopTestHub(child); }
                }
                return 0;
            }
            catch (Exception ex)
            {
                Console.Error.WriteLine(ex);
                return 1;
            }
        }
    }
}
