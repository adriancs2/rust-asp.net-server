using System.Text;
using static ApiHelper;

public class PageTemplate
{
    public string Title = "Journal";
    public string BodyClass = "journal";
    public string ExtraHeaderText = "";
    public string ExtraFooterText = "";
    public string Description = "Stories from the outdoors";

    public string Render(string body)
    {
        var markup = new StringBuilder();
        markup.Append($@"<!doctype html>
<html lang='en'><head><meta charset='utf-8'><meta name='viewport' content='width=device-width,initial-scale=1'>
<title>{EncodeHtml(Title)} — Fieldwork</title><meta name='description' content='{EncodeAttribute(Description)}'><meta property='og:title' content='{EncodeAttribute(Title)}'>
<link rel='icon' href='/assets/mark.svg?v=2'>{StaticAsset.Css("/assets/css/site.css")}{ExtraHeaderText}</head>
<body class='{BodyClass}'><header><nav><a class='brand' href='/'><img width='40' alt='' src='/assets/mark.svg?v=2'>Fieldwork</a>
<a href='/' class='journalLink'>Journal</a><a href='/#stories'>Explore</a>
<a class='adminLink' href='/admin'>Admin ↗</a></nav></header>
<main>{body}</main><footer>Fieldwork &nbsp; / &nbsp; An outdoor journal<a href='#'>Back to top ↑</a></footer>
{StaticAsset.Script("/assets/js/site.js")}{ExtraFooterText}</body></html>");
        return markup.ToString();
    }
}
