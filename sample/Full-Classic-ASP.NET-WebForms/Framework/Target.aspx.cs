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
    public partial class TargetPage : BasePage
    {
        protected void Page_Load(object sender, EventArgs e)
        {
            LifecyclePage source = PreviousPage as LifecyclePage;
            if (source != null)
                lblSource.Text = (source.IsCrossPagePostBack ? "Cross-page post" : "Transfer") + " with message " + Server.HtmlEncode(source.Message);
            else
                lblSource.Text = "Opened directly, from = " + (Request["from"] ?? "none");
        }
    }
}
