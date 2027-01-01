using System;
using System.Text;
using System.Web;
using System.Globalization;
using static ApiHelper;

namespace RH
{
    public class HomePage
    {
        public static string Date(obStory story) => DateTime.Parse(story.Modified).ToString("MMM d, yyyy", CultureInfo.InvariantCulture);

        static string Intro(obStory story)
        {
            string first = story.Body.Split('\n')[0];
            return EncodeHtml(first.Length > 155 ? first.Substring(0, 152) + "…" : first);
        }

        public static string Cards(string searchQuery, bool skip)
        {
            var markup = new StringBuilder();

            foreach (var story in Repo.List(false, searchQuery))
            {
                if (skip)
                {
                    skip = false;
                    continue;
                }

                markup.Append($@"
                    <a class='card' href='/story/{story.Slug}'>
                        <img alt='' src='{Covers.Url(story.Cover)}'>
                        <small>{EncodeHtml(story.Category)} <time>{Date(story)}</time></small>
                        <h3>{EncodeHtml(story.Title)}</h3><p>{Intro(story)}</p>
                    </a>");
            }

            return markup.Length == 0 ? "<p>No stories found.</p>" : markup.ToString();
        }

        public static void HandleRequest(string slug)
        {
            var list = Repo.List(false, "", slug);
            var template = new PageTemplate();

            if (list.Count == 0)
            {
                if (slug != "")
                {
                    Missing();
                }
                else
                {
                    Public(template.Render("<h1>No published stories yet</h1>"));
                }

                return;
            }

            var story = list[0];

            if (slug != "")
            {
                template.Title = story.Title;
                template.Description = story.Body.Substring(0, Math.Min(150, story.Body.Length));
                Public(template.Render($@"
                    <article><a href='/'>← Journal</a><h1>{EncodeHtml(story.Title)}</h1>
                        <small>{EncodeHtml(story.Category)} <time>{Date(story)}</time></small>
                        <img src='{Covers.Url(story.Cover, 1800)}' alt=''><div class='prose'>{RichText.Html(story)}</div></article>"));
                return;
            }

            Public(template.Render($@"
                <section class='hero'>
                    <img src='{Covers.Url(story.Cover, 1800)}' alt=''>
                    <div><small>Featured story</small><h1>{EncodeHtml(story.Title)}</h1>
                    <p>{Intro(story)}</p><a class='button' href='/story/{story.Slug}'>Read story <span>→</span></a></div>
                </section>
                <section id='stories'><div class='bar'><h2>Latest stories</h2>
                <input type='search' aria-label='Search all stories' placeholder='Search stories'></div>
                <div class='grid' aria-live='polite'>{Cards("", list.Count > 1)}</div></section>"));
        }
    }
}
