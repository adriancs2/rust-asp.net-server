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
    public partial class MenusPage : BasePage
    {
        protected void mnuActions_MenuItemClick(object sender, MenuEventArgs e)
        {
            lblMenu.Text = "Clicked " + e.Item.Text + " at " + e.Item.ValuePath + ", depth " + e.Item.Depth;
        }
    }
}
