using System;
using System.Data.SQLite;
using System.Collections.Generic;
using System.Text.RegularExpressions;
using System.IO;

public partial class Repo
{
    public static readonly string Folder = Path.Combine(AppDomain.CurrentDomain.BaseDirectory, "App_Data");
    static readonly object Gate = new object ();
    static volatile bool ready;
    public static readonly string[] Covers =
    {
        "Alpine",
        "Coast",
        "Forest",
        "Desert"
    };
    static SQLiteConnection Open()
    {
        var connection = new SQLiteConnection("Data Source=" + Path.Combine(Folder, "journal.db") + ";Version=3;");
        connection.Open();
        return connection;
    }

    static SQLiteCommand CreateCommand(SQLiteConnection connection, string sql, params object[] args)
    {
        var command = new SQLiteCommand(sql, connection);

        for (int i = 0; i < args.Length; i++)
        {
            command.Parameters.AddWithValue("@p" + i, args[i]);
        }

        return command;
    }

    public static void Initialize()
    {
        if (ready)
        {
            return;
        }

        lock (Gate)
        {
            if (ready)
            {
                return;
            }

            Directory.CreateDirectory(Folder);
            using (var connection = Open())
            using (var transaction = connection.BeginTransaction())
            {
                using (var command = CreateCommand(connection,
                    "CREATE TABLE IF NOT EXISTS login_sessions(token TEXT PRIMARY KEY,expires INTEGER); " +
                    "CREATE TABLE IF NOT EXISTS admins(id INTEGER PRIMARY KEY AUTOINCREMENT,username TEXT UNIQUE NOT NULL,password_hash TEXT NOT NULL); " +
                    "CREATE TABLE IF NOT EXISTS stories(id INTEGER PRIMARY KEY AUTOINCREMENT,title TEXT,slug TEXT UNIQUE,category TEXT,body TEXT,cover TEXT,published INTEGER,modified TEXT);"))
                {
                    command.ExecuteNonQuery();
                }

                using (var adminCheck = CreateCommand(connection, "SELECT COUNT(*) FROM admins"))
                {
                    if (Convert.ToInt32(adminCheck.ExecuteScalar()) == 0)
                    {
                        using (var seedAdmin = CreateCommand(connection,
                            "INSERT INTO admins(username,password_hash) VALUES(@p0,@p1)",
                            "admin", AppSession.Hash("admin")))
                        {
                            seedAdmin.ExecuteNonQuery();
                        }
                    }
                }

                using (var command = CreateCommand(connection,
                    "pragma user_version"))
                {
                    if (Convert.ToInt32(command.ExecuteScalar()) == 0)
                    {
                        Seed(connection, 1,
                            "Where the mountains meet the sky",
                            "Alpine",
                            "Travel",
                            "At first light, the trail above the tree line turns gold. We follow it north, into the quiet of the high country.",
                            "By the last switchback the air smelled of cold stone. Below us the little lakes were still in shadow, each one a dark thumbprint on the floor of the valley.\n\nWe had planned to reach the summit by breakfast. Instead we sat on a ledge and watched sunlight move down the opposite wall, one band of granite at a time. The coffee went cold before the light reached our boots.");
                        Seed(connection, 6,
                            "The long way to the sea",
                            "Coast",
                            "Travel",
                            "A walk along the headlands, following a footpath that disappears twice a day.",
                            "The tide was halfway out when we reached the first cove. A line of wet pebbles gave away the path, bending around a stack of black rock toward the next bay.\n\nOn the way back the same stones were under water. We climbed through the gorse and took the high road home.");
                        Seed(connection, 12,
                            "A field guide to stillness",
                            "Forest",
                            "Nature",
                            "In a stand of old-growth cedar, the smallest movements are the easiest to miss.",
                            "Choose a stump with a view of the forest floor. Sit for ten minutes. Listen for the first sound that repeats.\n\nMine was a drip from the end of a fern. By the time I stood up, a wren had crossed the path three times, carrying a different piece of moss on every trip.");
                        Seed(connection, 19,
                            "Shadows on the dunes",
                            "Desert",
                            "Photography",
                            "Notes on photographing the desert in the last fifteen minutes of daylight.",
                            "From the top of the ridge every fold in the sand seemed to point west. I put away the wide lens and framed just two curves of light.\n\nThe best exposure came after the sun had slipped behind the ridge. The sky was still bright enough to draw a thin blue line along the crest.");
                        using (var set = CreateCommand(connection,
                            "pragma user_version=1"))
                        {
                            set.ExecuteNonQuery();
                        }
                    }
                }

                using (var version = CreateCommand(connection,
                    "pragma user_version"))
                {
                    if (Convert.ToInt32(version.ExecuteScalar()) == 1)
                    {
                        using (var migrate = CreateCommand(connection,
                            "ALTER TABLE stories ADD COLUMN rich TEXT; " +
                            "CREATE TABLE media(name TEXT PRIMARY KEY,label TEXT NOT NULL); " +
                            "PRAGMA user_version=2"))
                        {
                            migrate.ExecuteNonQuery();
                        }
                    }
                }

                transaction.Commit();
            }

            ready = true;
        }
    }

    static void Seed(SQLiteConnection connection, int days, string title, string cover, string category, string intro, string text)
    {
        using (var command = CreateCommand(connection,
            "INSERT INTO stories(title,slug,category,body,cover,published,modified) VALUES(@p0,@p1,@p2,@p3,@p4,1,@p5)", title, title.ToLowerInvariant().Replace(' ', '-'), category, intro + "\n\n" + text, cover, DateTime.UtcNow.AddDays(-days).ToString("s")))
        {
            command.ExecuteNonQuery();
        }
    }

    public static List<obStory> List(bool admin = false, string searchQuery = "", string slug = "", long id = 0)
    {
        var result = new List<obStory>();
        using (var connection = Open())
        using (var command = CreateCommand(connection, @"SELECT * FROM stories WHERE (published=1 OR @p0=1)
            AND (@p1='' OR instr(lower(title||' '||category||' '||body),lower(@p1))>0)
            AND (@p2='' OR slug=@p2) AND (@p3=0 OR id=@p3) ORDER BY modified DESC,id DESC", admin ? 1 : 0, searchQuery, slug, id))
        using (var reader = command.ExecuteReader())
        {
            while (reader.Read())
            {
                result.Add(new obStory
                {
                    Id = reader.GetInt64(0),
                    Title = reader.GetString(1),
                    Slug = reader.GetString(2),
                    Category = reader.GetString(3),
                    Body = reader.GetString(4),
                    Cover = reader.GetString(5),
                    Published = reader.GetInt32(6) == 1,
                    Modified = reader.GetString(7),
                    Rich = reader.IsDBNull(8) ? null : reader.GetString(8)
                });
            }
        }

        return result;
    }

    public static bool IsValidImageUrl(string url)
    {
        if (string.IsNullOrWhiteSpace(url) || url.Length > 500)
        {
            return false;
        }

        return Uri.TryCreate(url.Trim(), UriKind.Absolute, out Uri uri) &&
            (uri.Scheme == Uri.UriSchemeHttp || uri.Scheme == Uri.UriSchemeHttps);
    }

    public static string Save(obStory story, bool delete)
    {
        if (!delete &&
            (story.Title.Length < 1 ||
                story.Title.Length > 150 ||
                story.Category.Length < 1 ||
                story.Category.Length > 35 ||
                story.Body.Length < 1 ||
                story.Body.Length > 80000 ||
                story.Slug.Length > 100 ||
                !Regex.IsMatch(story.Slug, @"^[a-z0-9]+(-[a-z0-9]+)*$") ||
                (Array.IndexOf(Covers, story.Cover) < 0 && !IsValidImageKey(story.Cover) && !IsValidImageUrl(story.Cover))))
        {
            return "Check the fields and use lowercase words separated by hyphens for the URL.";
        }

        string sql = delete
            ? "DELETE FROM stories WHERE id=@p0"
            : story.Id <= 0
            ? "INSERT INTO stories(title,slug,category,body,cover,published,modified,rich) VALUES(@p1,@p2,@p3,@p4,@p5,@p6,@p7,@p8)"
            : "UPDATE stories SET title=@p1,slug=@p2,category=@p3,body=@p4,cover=@p5,published=@p6,modified=@p7,rich=@p8 WHERE id=@p0";

        try
        {
            Directory.CreateDirectory(Folder);
            using (var connection = Open())
            using (var command = CreateCommand(connection, sql, story.Id, story.Title, story.Slug, story.Category, story.Body, story.Cover, story.Published ? 1 : 0, DateTime.UtcNow.ToString("s"), story.Rich))
            {
                return command.ExecuteNonQuery() == 1 ? null : "Story not found.";
            }
        }
        catch (SQLiteException exception)when (exception.ResultCode == SQLiteErrorCode.Constraint)
        {
            return "That URL is already in use.";
        }
    }

    public static List<KeyValuePair<long, string>> ListAdmins()
    {
        var list = new List<KeyValuePair<long, string>>();
        using (var connection = Open())
        using (var command = CreateCommand(connection, "SELECT id,username FROM admins ORDER BY id ASC"))
        using (var reader = command.ExecuteReader())
        {
            while (reader.Read())
            {
                list.Add(new KeyValuePair<long, string>(reader.GetInt64(0), reader.GetString(1)));
            }
        }

        return list;
    }

    public static string AddAdmin(string username, string password)
    {
        username = (username ?? "").Trim();
        if (username.Length < 2 || username.Length > 40 || !Regex.IsMatch(username, @"^[a-zA-Z0-9._-]+$"))
        {
            return "Username must be 2–40 letters, numbers, dots, underscores, or hyphens.";
        }

        if (string.IsNullOrEmpty(password) || password.Length < 4)
        {
            return "Password must be at least 4 characters.";
        }

        try
        {
            using (var connection = Open())
            using (var command = CreateCommand(connection,
                "INSERT INTO admins(username,password_hash) VALUES(@p0,@p1)",
                username, AppSession.Hash(password)))
            {
                command.ExecuteNonQuery();
                return null;
            }
        }
        catch (Exception)
        {
            return "That username already exists.";
        }
    }

    public static string DeleteAdmin(long id)
    {
        lock (Gate)
        {
            using (var connection = Open())
            {
                using (var countCmd = CreateCommand(connection, "SELECT COUNT(*) FROM admins"))
                {
                    if (Convert.ToInt64(countCmd.ExecuteScalar()) <= 1)
                    {
                        return "Cannot delete the last admin account.";
                    }
                }

                using (var delCmd = CreateCommand(connection, "DELETE FROM admins WHERE id=@p0", id))
                {
                    return delCmd.ExecuteNonQuery() == 1 ? null : "User not found.";
                }
            }
        }
    }

    public static string FirstAdmin()
    {
        using (var connection = Open())
        using (var command = CreateCommand(connection, "SELECT username FROM admins ORDER BY id ASC LIMIT 1"))
        {
            return command.ExecuteScalar() as string;
        }
    }

    public static string VerifyAdmin(string username, string password)
    {
        if (string.IsNullOrWhiteSpace(username) || string.IsNullOrEmpty(password))
        {
            return null;
        }

        using (var connection = Open())
        using (var command = CreateCommand(connection,
            "SELECT username FROM admins WHERE lower(username)=lower(@p0) AND password_hash=@p1 LIMIT 1",
            username.Trim(), AppSession.Hash(password)))
        {
            return command.ExecuteScalar() as string;
        }
    }

    public static long Session(string token, long expires = 0)
    {
        using (var connection = Open())
        {
            if (expires != 0)
            {
                using (var command = CreateCommand(connection,
                    "DELETE FROM login_sessions WHERE expires<=@p2 OR token=@p0; " +
                    "INSERT INTO login_sessions SELECT @p0,@p1 WHERE @p1>0", token, expires, DateTime.UtcNow.Ticks))
                {
                    command.ExecuteNonQuery();
                }
            }

            using (var command = CreateCommand(connection,
                "SELECT expires FROM login_sessions WHERE token=@p0", token))
            {
                return Convert.ToInt64(command.ExecuteScalar());
            }
        }
    }
}
