using System.Text;
using System.Web;
using static ApiHelper;

namespace RH
{
    public class MediaPage
    {
        public static string Panel(bool picker)
        {
            var markup = new StringBuilder();
            string top = picker ? "<button type='button' data-do='close'>Close</button>" : "<a href='/admin'>← Stories</a>";
            markup.Append($@"
                <section class='library'><div class='bar'><h2>Media library</h2>{top}</div>
                <label class='upload'>Upload images <input type='file' multiple accept='image/png,image/jpeg'></label>
                <p>JPEG or PNG · 5 MB each · Anyone with an image URL can view it.</p>
                <input type='search' aria-label='Find images' placeholder='Find images'>
                <output aria-live='polite'></output><div class='tiles'>");
            var items = Repo.Library();

            if (items.Count == 0)
            {
                markup.Append("<p>No images yet.</p>");
            }

            foreach (var item in items)
            {
                string actions = picker ? "<button type='button' data-do='pick'>Select</button>" : @"<button type='button' data-do='rename'>Rename</button>
                        <button type='button' class='plain' data-do='remove'>Delete</button>";
                markup.Append($@"
                    <section class='tile' data-key='{item.Key}'>
                        <a href='/image/{item.Key}' target='_blank' rel='noopener'><img loading='lazy' src='/image/{item.Key}' alt='{EncodeAttribute(item.Value)}'></a>
                        <strong>{EncodeHtml(item.Value)}</strong>{actions}
                    </section>");
            }

            markup.Append("</div></section>");
            return markup.ToString();
        }

        public static void HandleRequest()
        {
            var context = HttpContext.Current;

            if (!AppSession.IsLoggedIn)
            {
                context.Response.Redirect("/admin", false);
                return;
            }

            var template = new PageTemplate
            {
                Title = "Media library",
                BodyClass = "admin",
                ExtraHeaderText = StaticAsset.Css("/assets/css/admin.css"),
                ExtraFooterText = StaticAsset.Script("/assets/js/editor.js")
            };
            context.Response.Write(template.Render(AdminPage.AdminNav("media") + Panel(false)));
        }
    }
}
