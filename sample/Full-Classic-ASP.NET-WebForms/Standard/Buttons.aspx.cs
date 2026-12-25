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
    public partial class ButtonsPage : BasePage
    {
        private int Clicks
        {
            get { return (int)(ViewState["Clicks"] ?? 0); }
            set { ViewState["Clicks"] = value; }
        }

        protected void Page_Load(object sender, EventArgs e)
        {
            Log("Page_Load, IsPostBack = {0}", IsPostBack);
        }

        private void Show(string message)
        {
            Clicks++;
            lblCount.Text = Clicks.ToString();
            lblResult.Text = message;
            Log(message);
        }

        protected void btnSave_Click(object sender, EventArgs e)
        {
            Show("Click from " + ((Control)sender).ID);
        }

        protected void btnConfirm_Click(object sender, EventArgs e)
        {
            Show("Record deleted");
            btnConfirm.Enabled = false;
        }

        protected void Any_Command(object sender, CommandEventArgs e)
        {
            Show(string.Format("Command {0} with argument {1}", e.CommandName, e.CommandArgument));
        }

        protected void lnkRefresh_Click(object sender, EventArgs e)
        {
            Show("Refreshed");
        }

        protected void imgSave_Click(object sender, ImageClickEventArgs e)
        {
            Show("Image clicked at " + e.X + ", " + e.Y);
        }
    }
}
