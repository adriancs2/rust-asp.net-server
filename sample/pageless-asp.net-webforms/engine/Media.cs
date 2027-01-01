using System;
using System.Collections.Generic;
using System.IO;
using System.Text.RegularExpressions;
using System.Windows.Media.Imaging;

public partial class Repo
{
    public static string Uploads => Path.Combine(Folder, "uploads");

    public static bool IsValidImageKey(string key) => Regex.IsMatch(key ?? "", @"\A[a-f0-9]{32}\.(jpg|png)\z");

    public static Dictionary<string, string> Library()
    {
        var items = new Dictionary<string, string>();
        using (var connection = Open())
        using (var command = CreateCommand(connection,
            "SELECT name,label FROM media ORDER BY rowid DESC"))
        using (var reader = command.ExecuteReader())
        {
            while (reader.Read())
            {
                items.Add(reader.GetString(0), reader.GetString(1));
            }
        }

        return items;
    }

    public static string Upload(Stream input, int size, string filename)
    {
        string extension = Path.GetExtension(filename).ToLowerInvariant();

        if (size < 1 || size > 5242880 || !(extension == ".png" || extension == ".jpg" || extension == ".jpeg"))
        {
            return "Choose a PNG or JPEG up to 5 MB.";
        }

        var bytes = new MemoryStream();

        try
        {
            var decoder = BitmapDecoder.Create(input, BitmapCreateOptions.DelayCreation, BitmapCacheOption.OnDemand);
            bool isPng = decoder is PngBitmapDecoder;

            if (isPng != (extension == ".png") || (!isPng && !(decoder is JpegBitmapDecoder)))
            {
                return "Invalid image format.";
            }

            var frame = decoder.Frames[0];

            if ((long)frame.PixelWidth * frame.PixelHeight > 20000000 || Math.Max(frame.PixelWidth, frame.PixelHeight) > 10000)
            {
                return "Choose an image up to 20 megapixels and 10,000 pixels per side.";
            }

            BitmapEncoder encoder = isPng ? (BitmapEncoder)new PngBitmapEncoder() : new JpegBitmapEncoder
            {
                QualityLevel = 90
            };
            encoder.Frames.Add(BitmapFrame.Create(frame, null, null, null));
            encoder.Save(bytes);
        }
        catch (Exception)
        {
            return "Could not read the image. Choose a valid JPEG or PNG.";
        }

        string key = Guid.NewGuid().ToString("N") + (extension == ".png" ? ".png" : ".jpg");
        Directory.CreateDirectory(Uploads);
        string path = Path.Combine(Uploads, key);
        File.WriteAllBytes(path, bytes.ToArray());

        try
        {
            using (var connection = Open())
            using (var command = CreateCommand(connection,
                "INSERT INTO media VALUES(@p0,@p1)", key, Path.GetFileNameWithoutExtension(filename)))
            {
                command.ExecuteNonQuery();
            }
        }
        catch
        {
            File.Delete(path);
            throw;
        }

        return null;
    }

    public static string Change(string key, string label, bool remove)
    {
        if (!IsValidImageKey(key))
        {
            return "Invalid image.";
        }

        if (!remove && (label.Length < 1 || label.Length > 150))
        {
            return "Enter a name up to 150 characters.";
        }

        lock (Gate)
        {
            using (var connection = Open())
            {
                if (remove)
                {
                    using (var command = CreateCommand(connection,
                        "SELECT COUNT(*) FROM stories WHERE cover=@p0 OR instr(rich,@p0)>0", key))
                    {
                        if (Convert.ToInt64(command.ExecuteScalar()) != 0)
                        {
                            return "Remove this image from all stories and drafts before deleting it.";
                        }
                    }
                }

                using (var command = CreateCommand(connection, remove ? "DELETE FROM media WHERE name=@p0" : "UPDATE media SET label=@p1 WHERE name=@p0", key, label))
                {
                    if (command.ExecuteNonQuery() != 1)
                    {
                        return "Image not found.";
                    }
                }

                if (remove)
                {
                    File.Delete(Path.Combine(Uploads, key));
                }

                return null;
            }
        }
    }

    public static string Commit(obStory story, bool delete)
    {
        lock (Gate)
        {
            if (!delete)
            {
                if (IsValidImageKey(story.Cover) && !File.Exists(Path.Combine(Uploads, story.Cover)))
                {
                    return "Choose an available cover.";
                }

                foreach (Match imageMatch in Regex.Matches(story.Rich ?? "", @"src='/image/([^']+)'"))
                {
                    if (!IsValidImageKey(imageMatch.Groups[1].Value) || !File.Exists(Path.Combine(Uploads, imageMatch.Groups[1].Value)))
                    {
                        return "An inserted image is no longer available.";
                    }
                }
            }

            return Save(story, delete);
        }
    }
}
