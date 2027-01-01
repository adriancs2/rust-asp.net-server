public static class Covers
{
    public static string Url(string cover, int width = 900)
    {
        if (Repo.IsValidImageKey(cover))
        {
            return "/image/" + cover;
        }

        if (Repo.IsValidImageUrl(cover))
        {
            return ApiHelper.EncodeAttribute(cover.Trim());
        }

        string photo;

        switch (cover)
        {
            case "Coast":
                photo = "1473116763249-2faaef81ccda";
                break;

            case "Forest":
                photo = "1441974231531-c6227db76b6e";
                break;

            case "Desert":
                photo = "1509316785289-025f5b846b35";
                break;

            default:
                photo = "1464822759023-fed622ff2c3b";
                break;
        }

        return $"https://images.unsplash.com/photo-{photo}?auto=format&amp;fit=crop&amp;w={width}&amp;q=82";
    }
}
