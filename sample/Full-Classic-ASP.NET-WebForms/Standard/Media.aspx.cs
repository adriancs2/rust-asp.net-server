using System;
using System.Collections;
using System.Collections.Generic;
using System.Data;
using System.Drawing;
using System.Linq;
using System.Text;
using System.Web;
using System.Web.UI;
using System.Web.UI.HtmlControls;
using System.Web.UI.WebControls;

namespace ClassASPNET
{
    public partial class MediaPage : BasePage
    {
        public static string CurrentMethod(HttpContext context)
        {
            return "request method " + context.Request.HttpMethod;
        }

        protected void mapRegions_Click(object sender, ImageMapEventArgs e)
        {
            lblRegion.Text = "Region: " + e.PostBackValue;
        }

        protected void adHouse_AdCreated(object sender, AdCreatedEventArgs e)
        {
            Log("AdCreated: {0}", e.AlternateText);
        }
    }
}
