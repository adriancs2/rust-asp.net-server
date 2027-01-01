using System.Web;
using static ApiHelper;

namespace RH
{
    public class AdminApi
    {
        public static void HandleRequest()
        {
            var form = HttpContext.Current.Request.Unvalidated.Form;
            string action = form["action"];

            if (!Guard.Mutating(action == "login"))
            {
                Json(false, "Sign in from localhost to continue.", "", 403);
                return;
            }

            switch (action)
            {
                case "login":
                    string loginUser = (form["login"] ?? "").Trim();
                    string password = form["password"] ?? "";
                    string authenticatedUser;

                    if (string.IsNullOrEmpty(password) && AppSession.Local)
                    {
                        authenticatedUser = Repo.FirstAdmin();
                        if (string.IsNullOrEmpty(authenticatedUser))
                        {
                            Json(false, "No admin account found in database.");
                            return;
                        }
                    }
                    else
                    {
                        authenticatedUser = Repo.VerifyAdmin(loginUser, password);
                        if (string.IsNullOrEmpty(authenticatedUser))
                        {
                            Json(false, "Invalid login or password.");
                            return;
                        }
                    }

                    AppSession.Login(authenticatedUser);
                    Json(true, "Signed in as " + authenticatedUser, "/admin");
                    return;

                case "logout":
                    AppSession.Logout();
                    Json(true, "Signed out", "/");
                    return;

                case "save":
                case "delete":
                    if (!long.TryParse(form["id"], out long id))
                    {
                        Json(false, "Invalid ID");
                        return;
                    }

                    string Field(string key) => (form[key] ?? "").Trim();

                    string coverUrl = Field("coverUrl");
                    var story = new obStory
                    {
                        Id = id,
                        Title = Field("title"),
                        Slug = Field("slug"),
                        Category = Field("category"),
                        Cover = !string.IsNullOrEmpty(coverUrl) ? coverUrl : Field("cover"),
                        Body = Field("body"),
                        Published = form["published"] == "yes"
                    };

                    if (action == "save")
                    {
                        try
                        {
                            RichText.Parse(story, Field("rich"));
                        }
                        catch (System.Xml.XmlException)
                        {
                            Json(false, "Check your formatting. Use library or HTTPS/HTTP images and full HTTPS or HTTP links.");
                            return;
                        }
                    }

                    string error = Repo.Commit(story, action == "delete");
                    Json(error == null, error ?? "Saved", "/admin");
                    return;

                case "adduser":
                    string addErr = Repo.AddAdmin(form["username"], form["password"]);
                    Json(addErr == null, addErr ?? "User added", "/admin/user");
                    return;

                case "deleteuser":
                    if (!long.TryParse(form["id"], out long userId))
                    {
                        Json(false, "Invalid user ID");
                        return;
                    }

                    string delErr = Repo.DeleteAdmin(userId);
                    Json(delErr == null, delErr ?? "User deleted", "/admin/user");
                    return;

                default:
                    Json(false, "Unknown action");
                    return;
            }
        }
    }
}
