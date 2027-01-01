public class obStory
{
    private long id;
    private string rich;

    public string Rich
    {
        get => rich;
        set => rich = value;
    }

    private string title, slug, category, body, cover, modified;
    private bool published;

    public long Id
    {
        get => id;
        set => id = value;
    }

    public string Title
    {
        get => title;
        set => title = value;
    }

    public string Slug
    {
        get => slug;
        set => slug = value;
    }

    public string Category
    {
        get => category;
        set => category = value;
    }

    public string Body
    {
        get => body;
        set => body = value;
    }

    public string Cover
    {
        get => cover;
        set => cover = value;
    }

    public string Modified
    {
        get => modified;
        set => modified = value;
    }

    public bool Published
    {
        get => published;
        set => published = value;
    }
}
