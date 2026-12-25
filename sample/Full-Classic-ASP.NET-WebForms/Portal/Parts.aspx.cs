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
    public partial class PartsPage : BasePage
    {
        protected void Page_Init(object sender, EventArgs e)
        {
            calPart.TodaysDate = new DateTime(2025, 5, 5);
        }

        protected void Page_PreRender(object sender, EventArgs e)
        {
            lblParts.Text = string.Format("Mode {0}; parts {1}; zones {2}; first '{3}'", wpmMain.DisplayMode.Name, wpmMain.WebParts.Count, wpmMain.Zones.Count, wpmMain.WebParts[0].DisplayTitle);
        }
    }
}
