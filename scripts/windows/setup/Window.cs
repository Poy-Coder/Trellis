using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Drawing;
using System.IO;
using System.Linq;
using System.Threading;
using System.Threading.Tasks;
using System.Windows.Forms;

namespace TrellisSetup
{
    internal sealed class SetupWindow : Form
    {
        private readonly Payload package;
        private readonly Action<Location> installed;
        private readonly List<Location> options;
        private readonly ComboBox folders = new ComboBox();
        private readonly Button browse, primary, cancel;
        private readonly CheckBox desktop, startMenu, launch;
        private readonly Label title, version, intro, detail, status;
        private readonly ProgressBar progress = new ProgressBar();
        private readonly ToolTip tooltip = new ToolTip();
        private readonly Color ink = Color.FromArgb(30, 36, 54);
        private readonly Color subtle = Color.FromArgb(87, 96, 117);
        private readonly Color accent = Color.FromArgb(90, 77, 213);
        private bool busy;
        private Location Selected { get { return folders.SelectedIndex < 0 ? null : options[folders.SelectedIndex]; } }

        private Label TextLine(Control parent, int x, int y, int width, int height,
            string text, Color color, float size, bool bold = false)
        {
            var label = new Label {
                Bounds = new Rectangle(x, y, width, height), Text = text, ForeColor = color,
                Font = new Font(Font.FontFamily, size, bold ? FontStyle.Bold : FontStyle.Regular),
                UseMnemonic = false, TextAlign = ContentAlignment.MiddleLeft, BackColor = Color.Transparent
            };
            parent.Controls.Add(label);
            return label;
        }

        private Button ActionButton(Control parent, string text, int x, int y, int width, bool filled = false)
        {
            var button = new Button {
                Text = text, Bounds = new Rectangle(x, y, width, 38), FlatStyle = FlatStyle.Flat,
                BackColor = filled ? accent : Color.White, ForeColor = filled ? Color.White : ink,
                Cursor = Cursors.Hand, UseVisualStyleBackColor = false
            };
            button.FlatAppearance.BorderColor = filled ? accent : Color.FromArgb(206, 210, 224);
            button.FlatAppearance.MouseOverBackColor = filled ? Color.FromArgb(72, 60, 198) : Color.FromArgb(247, 248, 252);
            parent.Controls.Add(button);
            return button;
        }

        private CheckBox Choice(int x, int width, string text, bool value)
        {
            var check = new CheckBox {
                Bounds = new Rectangle(x, 316, width, 32), Text = text, Checked = value, ForeColor = ink,
                Cursor = Cursors.Hand
            };
            Controls.Add(check);
            return check;
        }

        internal SetupWindow(Payload payload, List<Location> detected, string standard, Action<Location> onInstalled = null)
        {
            package = payload;
            installed = onInstalled ?? Finish;
            options = detected;
            AutoScaleDimensions = new SizeF(96, 96);
            AutoScaleMode = AutoScaleMode.Dpi;
            Font = new Font("Microsoft YaHei UI", 10f);
            ClientSize = new Size(636, 464);
            FormBorderStyle = FormBorderStyle.FixedDialog;
            MaximizeBox = false;
            StartPosition = FormStartPosition.CenterScreen;
            BackColor = Color.White;
            Text = "Trellis  ·  安装与升级";
            Icon = Icon.ExtractAssociatedIcon(Application.ExecutablePath);
            Controls.Add(new PictureBox {
                Image = new Icon(Icon, 48, 48).ToBitmap(), SizeMode = PictureBoxSizeMode.Zoom,
                Bounds = new Rectangle(30, 29, 54, 54)
            });
            title = TextLine(this, 98, 18, 510, 42, "安装 Trellis", ink, 18, true);
            version = TextLine(this, 100, 58, 498, 27, "", subtle, 10);
            TextLine(this, 28, 106, 560, 28, "安装位置", ink, 10, true);
            folders.SetBounds(32, 147, 451, 32);
            folders.DropDownStyle = ComboBoxStyle.DropDownList;
            folders.DropDownWidth = 574;
            folders.ItemHeight = 26;
            folders.AccessibleName = "安装位置";
            Controls.Add(folders);
            browse = ActionButton(this, "选择文件夹", 496, 141, 108);
            browse.Click += Browse;
            var note = new Panel { Bounds = new Rectangle(32, 200, 572, 99), BackColor = Color.FromArgb(244, 243, 255) };
            Controls.Add(note);
            intro = TextLine(note, 14, 10, 543, 26, "", accent, 10, true);
            detail = TextLine(note, 14, 36, 543, 54, "", subtle, 9.6f);
            desktop = Choice(32, 180, "创建桌面快捷方式", false);
            startMenu = Choice(221, 180, "添加到开始菜单", detected.Count == 0);
            launch = Choice(418, 194, "完成后打开工作台", true);
            status = TextLine(this, 30, 349, 576, 30, "", subtle, 9);
            progress.SetBounds(0, 388, 636, 4);
            progress.Style = ProgressBarStyle.Marquee;
            progress.Visible = false;
            Controls.Add(progress);
            var footer = new Panel { Bounds = new Rectangle(0, 392, 636, 72), BackColor = Color.FromArgb(248, 249, 252) };
            Controls.Add(footer);
            TextLine(footer, 29, 16, 245, 40, "Windows x64  ·  仅当前用户", subtle, 9);
            cancel = ActionButton(footer, "取消", 343, 17, 99);
            primary = ActionButton(footer, "立即安装", 455, 17, 149, true);
            cancel.Click += delegate { Close(); };
            CancelButton = cancel;
            AcceptButton = primary;
            primary.Click += Apply;
            FormClosing += delegate(object sender, FormClosingEventArgs e) { e.Cancel = busy; };
            launch.CheckedChanged += delegate { RefreshChoice(); };
            folders.SelectedIndexChanged += delegate { RefreshChoice(); };
            if (options.Count == 0)
            {
                try { options.Add(new Location(standard)); }
                catch (Exception) { /* Keep manual selection available if the default is occupied. */ }
            }
            foreach (var option in options) folders.Items.Add(option.Root);
            if (options.Count == 1) folders.SelectedIndex = 0;
            RefreshChoice();
        }

        private void Browse(object sender, EventArgs e)
        {
            using (var picker = new FolderBrowserDialog {
                Description = "请选择旧版 Trellis.exe 所在的文件夹。新安装请选择一个空文件夹。",
                ShowNewFolderButton = true
            })
            {
                if (picker.ShowDialog(this) != DialogResult.OK) return;
                try
                {
                    var location = new Location(picker.SelectedPath);
                    int index = options.FindIndex(item => TrellisSetup.Location.Same.Equals(location.Root, item.Root));
                    if (index < 0)
                    {
                        index = options.Count;
                        options.Add(location);
                        folders.Items.Add(location.Root);
                    }
                    else options[index] = location;
                    folders.SelectedIndex = index;
                    RefreshChoice();
                }
                catch (Exception ex) { ShowError(ex); }
            }
        }

        private void RefreshChoice()
        {
            Location destination = Selected;
            bool update = destination != null && destination.Installed != null;
            bool same = update && destination.Installed == package.Version;
            bool newer = update && destination.Installed > package.Version;
            primary.Enabled = !busy && destination != null && !newer;
            status.Text = launch.Checked ? "正式工作台启动后会读取本机支持的 Agent 记录。" : "完成后可从安装目录打开 Trellis.exe。";
            if (destination == null)
            {
                if (options.Count == 0)
                {
                    title.Text = "选择安装位置";
                    version.Text = "版本  " + Build.Version;
                    intro.Text = "默认目录不可用，已保留原有文件";
                    detail.Text = "点「选择文件夹」，选择旧版 Trellis.exe 所在目录，首次安装请选择一个空文件夹。";
                    primary.Text = "选择位置后继续";
                    return;
                }
                title.Text = "选择要升级的工作台";
                version.Text = "检测到 " + options.Count + " 个安装位置   ·   新版本 " + Build.Version;
                intro.Text = "发现多份 Trellis，请选择平时使用的那一份";
                detail.Text = "请在上方选择原来使用的目录。只更新选中的工作台，其他副本和数据会原样保留。";
                primary.Text = "确认位置";
                return;
            }
            tooltip.SetToolTip(folders, destination.Root);
            title.Text = newer ? "已安装更高版本" : same ? "检查 Trellis 安装" : update ? "升级 Trellis" : "安装 Trellis";
            version.Text = update ? "当前版本  " + destination.Installed + "     /     安装包  " + Build.Version :
                "版本  " + Build.Version;
            if (update) version.Text += destination.HasData ? "     ·     含本地数据目录" : "     ·     无本地数据目录";
            string action = same ? "修复" : update ? "升级" : "安装";
            primary.Text = launch.Checked ? action + "并打开" : "立即" + action;
            if (newer)
            {
                intro.Text = "无法使用旧安装包降级";
                detail.Text = "请选择其他安装位置，或从 GitHub 下载最新安装程序。";
            }
            else if (destination.Pending)
            {
                intro.Text = "上次更新未完成";
                detail.Text = "将先检查并恢复上次操作，再继续安装。请保存工作台中尚未提交的内容。";
            }
            else if (update)
            {
                intro.Text = same ? "保留原数据，检查并修复程序文件" : "原地升级，保留数据和快捷方式";
                detail.Text = "请先保存工作。安装器会关闭此目录的工作台和 Hub，备份数据库后再更新。成功后保留最近 3 份可验证的自动备份。";
            }
            else
            {
                intro.Text = "以前使用过 Trellis？";
                detail.Text = "点「选择文件夹」，选中旧版 Trellis.exe 所在目录即可升级。首次安装可直接继续。";
            }
        }

        private void ShowError(Exception ex)
        {
            MessageBox.Show(this, ex.Message, "Trellis · 无法完成安装", MessageBoxButtons.OK, MessageBoxIcon.Warning);
        }

        private bool ConfirmLegacy()
        {
            return (bool)Invoke(new Func<bool>(() =>
                MessageBox.Show(this, "旧版工作台或 Hub 仍在运行。关闭它们可能丢失未提交的输入，请确认已保存工作。\n\n" +
                    Selected.Root + "\n\n是否关闭此目录中的旧版进程并继续？", "Trellis · 关闭旧版",
                    MessageBoxButtons.YesNo, MessageBoxIcon.Warning, MessageBoxDefaultButton.Button2) == DialogResult.Yes));
        }

        private void SetBusy(bool value)
        {
            busy = value;
            foreach (Control c in new Control[] { folders, browse, desktop, startMenu, launch, cancel }) c.Enabled = !value;
            primary.Enabled = !value;
            progress.Visible = value;
            if (!value) RefreshChoice();
        }

        private async void Apply(object sender, EventArgs e)
        {
            Location target = Selected;
            if (busy || target == null) return;
            SetBusy(true);
            try
            {
                await Task.Run(() => Transaction.Install(package, target,
                    () => Running.Stop(target.Root, ConfirmLegacy),
                    stage => Invoke(new Action(() => status.Text = stage + "…"))));
            }
            catch (OperationCanceledException) { SetBusy(false); return; }
            catch (Exception ex)
            {
                SetBusy(false);
                ShowError(ex);
                return;
            }
            installed(target);
            busy = false;
            Close();
        }

        private void Finish(Location target)
        {
            string note = Integration.Finish(target.Root, desktop.Checked, startMenu.Checked);
            bool opened = false;
            try
            {
                if (launch.Checked && Running.AnotherCopy(target.Root))
                    note += "\n其他目录的 Trellis 仍在运行，已保留该实例。退出它后再打开此处的工作台。";
                else if (launch.Checked)
                {
                    Process.Start(new ProcessStartInfo(Path.Combine(target.Root, "Trellis.exe")) {
                        WorkingDirectory = target.Root, UseShellExecute = false
                    });
                    opened = true;
                }
            }
            catch (Exception) { note += "\n工作台未能自动打开，请在安装目录中双击 Trellis.exe。"; }
            if (!opened || note.Length > 0)
                MessageBox.Show(this, "已安装 Trellis " + Build.Version + "\n" + target.Root + "\n\n" + note.Trim(),
                    "Trellis · 安装完成", MessageBoxButtons.OK, MessageBoxIcon.Information);
        }
    }

    internal static class Program
    {
        [STAThread]
        internal static int Main(string[] args)
        {
            try
            {
                var payload = Payload.Read();
                if (args.Length == 1 && args[0] == "--verify") return 0;
                if (args.Length != 0) return 2;
                Application.EnableVisualStyles();
                Application.SetCompatibleTextRenderingDefault(false);
                bool first;
                using (var instance = new Mutex(true, @"Local\Trellis.Setup.PoyCoder", out first))
                {
                    if (!first)
                    {
                        MessageBox.Show("已有一个安装程序正在运行。", "Trellis");
                        return 1;
                    }
                    Application.Run(new SetupWindow(payload, Integration.Discover(), Integration.StandardPath));
                }
                return 0;
            }
            catch (Exception ex)
            {
                if (args.Length == 0) MessageBox.Show(ex.Message, "Trellis · 安装程序", MessageBoxButtons.OK, MessageBoxIcon.Error);
                return 1;
            }
        }
    }
}
