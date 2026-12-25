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
    public partial class HtmlControlsPage : BasePage
    {
        protected void Page_Load(object sender, EventArgs e)
        {
            HtmlGenericControl extra = new HtmlGenericControl("strong");
            extra.InnerText = "Added <in> code";
            hBox.Controls.Add(extra);
            hBox.Attributes["data-kind"] = "generic";
            hBox.Style["margin-bottom"] = "10px";

            HtmlTableRow row = new HtmlTableRow();
            row.Cells.Add(new HtmlTableCell { InnerText = "Three", ColSpan = 2 });
            hTable.Rows.Add(row);

            HtmlMeta meta = new HtmlMeta { Name = "generator-note", Content = "classic" };
            Header.Controls.Add(meta);
            if (!IsPostBack)
                hSelect.Items.Add(new ListItem("Delta", "d"));
        }

        protected void Any_ServerChange(object sender, EventArgs e)
        {
            Log("ServerChange: {0}", ((HtmlControl)sender).ID);
        }

        protected void hSubmit_ServerClick(object sender, EventArgs e)
        {
            hOutput.InnerHtml = "<b>" + Server.HtmlEncode(hText.Value) + "</b>, " + Server.HtmlEncode(hArea.Value) + ", " + hSelect.Value + ", " + hCheck.Checked + ", " + (hRadioB.Checked ? "B" : "A") + ", " + hHidden.Value + ", " + hEmail.Value;
        }

        protected void Any_ServerClick(object sender, EventArgs e)
        {
            hOutput.InnerText = "Clicked " + ((HtmlControl)sender).TagName + " " + ((Control)sender).ID;
        }

        protected void hImage_ServerClick(object sender, ImageClickEventArgs e)
        {
            hOutput.InnerText = "Image at " + e.X + "," + e.Y;
        }
    }
}
