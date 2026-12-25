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
    public partial class ListsPage : BasePage
    {
        protected void Page_Load(object sender, EventArgs e)
        {
            if (!IsPostBack)
            {
                ddlProduct.DataSource = SampleData.Products.Take(5);
                ddlProduct.DataBind();
                ddlProduct.SelectedValue = "3";
            }
        }

        protected void Any_SelectedIndexChanged(object sender, EventArgs e)
        {
            ListControl list = (ListControl)sender;
            Log("SelectedIndexChanged: {0} = {1}", list.ID, list.SelectedValue);
        }

        protected void Any_CheckedChanged(object sender, EventArgs e)
        {
            CheckBox box = (CheckBox)sender;
            Log("CheckedChanged: {0} = {1}", box.ID, box.Checked);
        }

        protected void blActions_Click(object sender, BulletedListEventArgs e)
        {
            Log("BulletedList click: {0}", blActions.Items[e.Index].Text);
        }

        private static string Selected(ListControl list)
        {
            List<string> values = new List<string>();
            foreach (ListItem item in list.Items)
            {
                if (item.Selected)
                    values.Add(item.Value);
            }
            return string.Join("+", values.ToArray());
        }

        protected void btnRead_Click(object sender, EventArgs e)
        {
            lblSummary.Text = string.Format("City {0}; product {1}; skills {2}; days {3}; size {4}; news {5}; card {6}",
                ddlCity.SelectedItem.Text, ddlProduct.SelectedItem.Text, Selected(lstSkills), Selected(cblDays), rblSize.SelectedValue, chkNews.Checked, radCard.Checked);
        }

        protected void btnChange_Click(object sender, EventArgs e)
        {
            ddlCity.ClearSelection();
            ddlCity.Items.FindByValue("osl").Selected = true;
            ddlCity.Items.Insert(1, new ListItem("Penang", "pen"));
            lstSkills.Items.RemoveAt(0);
            lstSkills.Items.Add("Python");
            lstSkills.Items.FindByText("Python").Selected = true;
            rblSize.SelectedIndex = 0;
            cblDays.Items[1].Selected = true;
            lblSummary.Text = "Items: " + lstSkills.Items.Count + ", selected " + ddlCity.SelectedIndex;
        }
    }
}
