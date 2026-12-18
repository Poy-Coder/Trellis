using System;
using System.Collections.Generic;
using System.IO;
using System.IO.Compression;
using System.Linq;
using System.Reflection;
using System.Security.Cryptography;
using System.Text;

namespace TrellisSetup
{
    // The resource is the entire, already verified release ZIP. Build is a
    // generated class containing only its version, digest and fixed filenames.
    internal sealed class Payload
    {
        internal readonly Dictionary<string, byte[]> Files = new Dictionary<string, byte[]>(StringComparer.Ordinal);
        internal readonly Version Version = new Version(Build.Version);
        internal readonly Dictionary<string, string> Digests = new Dictionary<string, string>();

        internal static string Hash(Stream input)
        {
            using (var sha = SHA256.Create())
                return BitConverter.ToString(sha.ComputeHash(input)).Replace("-", "").ToLowerInvariant();
        }

        internal static string HashFile(string path)
        {
            using (var file = File.OpenRead(path))
                return Hash(file);
        }

        internal static Payload Read()
        {
            using (var zip = Assembly.GetExecutingAssembly().GetManifestResourceStream("Trellis.Windows.zip"))
            {
                Require(zip != null && Hash(zip) == Build.Digest, "安装包校验失败，请重新下载安装程序。");
                zip.Position = 0;
                var result = new Payload();
                string prefix = "Trellis-v" + Build.Version + "-windows-x64/";
                using (var archive = new ZipArchive(zip, ZipArchiveMode.Read))
                {
                    Require(archive.Entries.Count == Build.Files.Length &&
                        archive.Entries.Sum(entry => entry.Length) < 256L * 1024 * 1024, "安装包文件数量或大小无效。");
                    foreach (var entry in archive.Entries)
                    {
                        string name = entry.Name;
                        Require(Build.Files.Contains(name) && entry.FullName == prefix + name &&
                            !result.Files.ContainsKey(name) && entry.Length > 0, "安装包包含意外文件。");
                        using (var stream = entry.Open())
                        using (var buffer = new MemoryStream())
                        {
                            stream.CopyTo(buffer);
                            Require(buffer.Length == entry.Length, "安装包不完整。");
                            result.Files.Add(name, buffer.ToArray());
                            buffer.Position = 0;
                            result.Digests.Add(name, Hash(buffer));
                        }
                    }
                }
                Require(Encoding.UTF8.GetString(result.Files["START-HERE.txt"])
                    .StartsWith("Trellis " + Build.Version + " ", StringComparison.Ordinal), "安装包版本不匹配。");
                return result;
            }
        }

        internal static void Require(bool condition, string message)
        {
            if (!condition) throw new InvalidDataException(message);
        }
    }
}
