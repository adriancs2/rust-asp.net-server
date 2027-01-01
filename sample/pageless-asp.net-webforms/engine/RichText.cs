using System;
using System.IO;
using System.Xml;
using System.Text;
using System.Text.RegularExpressions;
using static ApiHelper;

public static class RichText
{
    public static string Html(obStory story) => story.Rich ?? EncodeHtml(story.Body ?? "").Replace("\r", "").Replace("\n", "<br>");

    public static void Parse(obStory story, string source)
    {
        var html = new StringBuilder();
        var plain = new StringBuilder();
        var settings = new XmlReaderSettings
        {
            DtdProcessing = DtdProcessing.Prohibit,
            XmlResolver = null,
            MaxCharactersInDocument = 250000
        };
        using (var reader = XmlReader.Create(new StringReader(source), settings))
        {
            while (reader.Read())
            {
                if (reader.Depth > 60)
                {
                    throw new XmlException();
                }

                if (reader.NodeType == XmlNodeType.Text || reader.NodeType == XmlNodeType.Whitespace || reader.NodeType == XmlNodeType.SignificantWhitespace || reader.NodeType == XmlNodeType.CDATA)
                {
                    html.Append(EncodeHtml(reader.Value));
                    plain.Append(reader.Value);
                    continue;
                }

                if (reader.Depth == 0 || (reader.NodeType != XmlNodeType.Element && reader.NodeType != XmlNodeType.EndElement))
                {
                    continue;
                }

                string tag = reader.LocalName;
                bool close = reader.NodeType == XmlNodeType.EndElement;

                switch (tag)
                {
                    case "img":
                        if (close)
                        {
                            continue;
                        }

                        string imageSource = reader.GetAttribute("src") ?? "";

                        bool isLocalImage = imageSource.StartsWith("/image/", StringComparison.Ordinal) && Repo.IsValidImageKey(imageSource.Substring(7));
                        bool isExternalImage = Repo.IsValidImageUrl(imageSource);

                        if (!isLocalImage && !isExternalImage)
                        {
                            throw new XmlException();
                        }

                        html.Append($"<img src='{EncodeAttribute(imageSource)}' alt='{EncodeAttribute(reader.GetAttribute("alt") ?? "")}'>");
                        continue;

                    case "br":
                        if (!close)
                        {
                            html.Append("<br>");
                            plain.AppendLine();
                        }

                        continue;

                    case "a":
                        if (close)
                        {
                            html.Append("</a>");
                            continue;
                        }

                        string url = reader.GetAttribute("href") ?? "";

                        if (!Uri.TryCreate(url, UriKind.Absolute, out Uri linkUri) || (linkUri.Scheme != "http" && linkUri.Scheme != "https"))
                        {
                            throw new XmlException();
                        }

                        html.Append($"<a href='{EncodeAttribute(linkUri.AbsoluteUri)}'>");

                        if (reader.IsEmptyElement)
                        {
                            html.Append("</a>");
                        }

                        continue;

                    case "p":
                    case "div":
                    case "h2":
                    case "h3":
                    case "li":
                    case "ul":
                    case "ol":
                    case "blockquote":
                        if (plain.Length > 0 && plain[plain.Length - 1] != '\n')
                        {
                            plain.AppendLine();
                        }

                        break;

                    case "strong":
                    case "b":
                    case "em":
                    case "i":
                    case "u":
                    case "s":
                    case "strike":
                        break;

                    default:
                        continue;
                }

                html.Append(close ? $"</{tag}>" : $"<{tag}>");

                if (!close && reader.IsEmptyElement)
                {
                    html.Append($"</{tag}>");
                }
            }
        }

        story.Body = plain.ToString().Trim();
        story.Rich = html.ToString();
    }
}
