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
    public partial class ContainersPage : BasePage
    {
        private int FieldCount
        {
            get { return ViewState["FieldCount"] == null ? 1 : (int)ViewState["FieldCount"]; }
            set { ViewState["FieldCount"] = value; }
        }

        protected void Page_Load(object sender, EventArgs e)
        {
            for (int i = 1; i <= FieldCount; i++)
                AddField(i);

            foreach (string name in new[] { "Build", "Test" })
            {
                TableRow row = new TableRow();
                row.Cells.Add(new TableCell { Text = name });
                TableCell weeks = new TableCell();
                weeks.Controls.Add(new Label { Text = name.Length.ToString(), CssClass = "tag" });
                row.Cells.Add(weeks);
                tblPlan.Rows.AddAt(tblPlan.Rows.Count - 1, row);
            }
        }

        private void AddField(int number)
        {
            Panel panel = new Panel { CssClass = "field" };
            TextBox box = new TextBox { ID = "dyn" + number };
            box.TextChanged += Dynamic_TextChanged;
            box.Attributes["data-number"] = number.ToString();
            box.Style.Add("width", "12em");
            box.Style[HtmlTextWriterStyle.MarginRight] = "4px";
            panel.Controls.Add(box);
            panel.Controls.Add(new LiteralControl("field " + number));
            phDynamic.Controls.Add(panel);
        }

        private void Dynamic_TextChanged(object sender, EventArgs e)
        {
            TextBox box = (TextBox)sender;
            Log("Dynamic TextChanged: {0} = {1}", box.ID, box.Text);
        }

        protected void btnAddRow_Click(object sender, EventArgs e)
        {
            FieldCount++;
            AddField(FieldCount);
            TextBox first = (TextBox)phDynamic.FindControl("dyn1");
            lblDynamic.Text = "Fields: " + FieldCount + ", first: " + first.Text;
        }

        protected void btnPanel_Click(object sender, EventArgs e)
        {
            Log("Default button: {0}", txtPanel.Text);
        }

        protected void chkShow_CheckedChanged(object sender, EventArgs e)
        {
            pnlGroup.Visible = chkShow.Checked;
        }

        protected void mvSteps_ActiveViewChanged(object sender, EventArgs e)
        {
            Log("ActiveViewChanged: {0}", mvSteps.GetActiveView().ID);
        }

        protected void View_Activate(object sender, EventArgs e)
        {
            Log("Activate: {0}", ((View)sender).ID);
        }

        protected void View_Deactivate(object sender, EventArgs e)
        {
            Log("Deactivate: {0}", ((View)sender).ID);
        }
    }
}
