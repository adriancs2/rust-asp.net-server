using System;
using System.Web;
using System.Text;
using static ApiHelper;

namespace RH
{
    public class AdminPage
    {
        public static string AdminNav(string active)
        {
            string storiesClass = active == "stories" ? " class='active'" : "";
            string usersClass = active == "users" ? " class='active'" : "";
            string mediaClass = active == "media" ? " class='active'" : "";
            return $@"
                <nav class='subnav' aria-label='Admin sections'>
                    <a href='/admin'{storiesClass}>Stories</a>
                    <a href='/admin/user'{usersClass}>Users</a>
                    <a href='/media'{mediaClass}>Media library</a>
                </nav>";
        }

        public static void HandleUsers()
        {
            var response = HttpContext.Current.Response;
            if (!AppSession.IsLoggedIn)
            {
                response.Redirect("/admin", false);
                return;
            }

            var template = new PageTemplate
            {
                Title = "Users",
                BodyClass = "admin",
                ExtraHeaderText = StaticAsset.Css("/assets/css/admin.css")
            };

            var markup = new StringBuilder();
            markup.Append(AdminNav("users"));
            markup.Append("<div class='bar'><h2>Users</h2></div>");

            foreach (var admin in Repo.ListAdmins())
            {
                markup.Append($@"
                    <div class='row'>
                        <strong>{EncodeHtml(admin.Value)}</strong>
                        <span>Admin #{admin.Key}</span>
                        <form class='inline'><input type='hidden' name='id' value='{admin.Key}'><button type='submit' class='plain' value='deleteuser'>Delete</button><output></output></form>
                    </div>");
            }

            markup.Append(@"
                <form class='editor'>
                    <h3>Add user</h3>
                    <label>Username<input name='username' required maxlength='40' pattern='[a-zA-Z0-9._-]+'></label>
                    <label>Password<input type='password' name='password' required minlength='4' autocomplete='new-password'></label>
                    <button type='submit' value='adduser'>Add user</button>
                    <output></output>
                </form>
                <form><button type='submit' class='plain' value='logout'>Sign out</button><output></output></form>");

            response.Write(template.Render(markup.ToString()));
        }

        public static void HandleRequest(string key)
        {
            var template = new PageTemplate
            {
                Title = "Editor",
                BodyClass = "admin",
                ExtraHeaderText = StaticAsset.Css("/assets/css/admin.css")
            };
            var response = HttpContext.Current.Response;

            if (!AppSession.IsLoggedIn)
            {
                string devNote = AppSession.Local
                    ? "<p>Dev Environment, allow login with blank password on localhost.</p>"
                    : "<p>Sign in with your editor credentials.</p>";
                response.Write(template.Render($@"
                    <form class='login'><h2>Editor sign in</h2>{devNote}
                    <label>Login<input name='login' autocomplete='username'></label>
                    <label>Password<input type='password' name='password' autocomplete='current-password'></label>
                    <button type='submit' value='login'>Sign in →</button><output></output></form>"));
                return;
            }

            template.ExtraFooterText = StaticAsset.Script("/assets/js/editor.js");
            var markup = new StringBuilder();

            if (key == "")
            {
                markup.Append(AdminNav("stories"));
                markup.Append(@"
                    <div class='bar'><h2>Stories</h2><a class='button' href='/edit/new'>+ New story</a></div>");

                foreach (var story in Repo.List(true))
                {
                    string status = story.Published ? "Published" : "Draft";
                    markup.Append($@"
                        <a class='row' href='/edit/{story.Id}'><img src='{Covers.Url(story.Cover, 1800)}' alt=''>
                            <strong>{EncodeHtml(story.Title)}</strong><span>{status}</span><time>{HomePage.Date(story)}</time> Edit →</a>");
                }

                markup.Append("<form><button type='submit' class='plain' value='logout'>Sign out</button><output></output></form>");
            }
            else
            {
                var story = new obStory
                {
                    Category = "Nature"
                };

                if (key != "new")
                {
                    if (!long.TryParse(key, out long id) || id <= 0)
                    {
                        Missing();
                        return;
                    }

                    var rows = Repo.List(true, "", "", id);

                    if (rows.Count == 0)
                    {
                        Missing();
                        return;
                    }

                    story = rows[0];
                }

                string heading = story.Id == 0 ? "New story" : "Edit story";
                string remove = story.Id > 0 ? "<button type='submit' class='plain' value='delete' formnovalidate>Delete story</button>" : "";
                bool isDirectUrl = Repo.IsValidImageUrl(story.Cover);
                string directUrlValue = isDirectUrl ? story.Cover : "";
                markup.Append(AdminNav("stories"));
                markup.Append($@"
                    <form class='editor'><a href='/admin'>← All stories</a><h2>{heading}</h2>
                    <input type='hidden' name='id' value='{story.Id}'>
                    <label>Title<input name='title' maxlength='150' required value='{EncodeAttribute(story.Title)}'></label>
                    <label>URL slug · /story/<input name='slug' required maxlength='100' pattern='[a-z0-9]+(-[a-z0-9]+)*' value='{EncodeAttribute(story.Slug)}'></label>
                    <label>Category<input name='category' required maxlength='35' value='{EncodeAttribute(story.Category)}'></label>
                    <fieldset><legend>Cover</legend>");

                foreach (string cover in Repo.Covers)
                {
                    string check = (!isDirectUrl && (story.Cover ?? Repo.Covers[0]) == cover) ? "checked" : "";
                    markup.Append($@"
                        <label><img src='{Covers.Url(cover)}' alt=''><input type='radio' name='cover' value='{cover}' {check}>{cover}</label>");
                }

                string custom = Repo.IsValidImageKey(story.Cover) ? "checked" : "";
                string preview = custom == "" ? "" : $"<img src='/image/{story.Cover}' alt='Selected cover'>";
                string urlPreview = isDirectUrl ? $"<img class='cover-url-preview' src='{EncodeAttribute(directUrlValue)}' alt='Direct URL cover preview'>" : "";
                string publishedAttribute = story.Published ? "checked" : "";
                markup.Append($@"
                    <label id='custom' {(custom == "" ? "hidden" : "")}>{preview}<input type='radio' name='cover' value='{EncodeAttribute(story.Cover)}' {custom}>Library</label>
                    </fieldset><button type='button' data-do='cover'>Choose library cover</button>
                    <label>Direct cover image URL (optional, e.g. Unsplash / Pexels)<input type='url' name='coverUrl' placeholder='https://images.unsplash.com/... or https://images.pexels.com/...' value='{EncodeAttribute(directUrlValue)}'>{urlPreview}</label>
                    <h3>Story</h3><div class='toolbar' role='toolbar' aria-label='Text formatting'>
                    <button type='button' data-cmd='undo' title='Undo'>↶</button>
                    <button type='button' data-cmd='redo' title='Redo'>↷</button>
                    <button type='button' data-cmd='formatBlock' data-value='p'>Text</button>
                    <button type='button' data-cmd='formatBlock' data-value='h2'>H2</button>
                    <button type='button' data-cmd='formatBlock' data-value='h3'>H3</button>
                    <button type='button' data-cmd='bold' title='Bold'><b>B</b></button>
                    <button type='button' data-cmd='italic' title='Italic'><i>I</i></button>
                    <button type='button' data-cmd='underline' title='Underline'><u>U</u></button>
                    <button type='button' data-cmd='insertUnorderedList'>• List</button>
                    <button type='button' data-cmd='insertOrderedList'>1. List</button>
                    <button type='button' data-cmd='formatBlock' data-value='blockquote'>Quote</button>
                    <button type='button' data-cmd='createLink'>Link</button>
                    <button type='button' data-cmd='unlink'>Unlink</button>
                    <button type='button' data-cmd='removeFormat'>Clear</button>
                    <button type='button' data-do='insert'>+ Image</button>
                    <button type='button' data-do='insertUrl'>+ Image URL</button></div>
                    <div class='prose' role='textbox' aria-label='Story' aria-multiline='true' contenteditable='true'>{RichText.Html(story)}</div>
                    <label><input type='checkbox' name='published' value='yes' {publishedAttribute}> Published · Make visible in the journal</label>
                    <button type='submit' value='save'>Save story</button>{remove}<output></output></form><dialog aria-label='Choose image'></dialog>");
            }

            response.Write(template.Render(markup.ToString()));
        }
    }
}
