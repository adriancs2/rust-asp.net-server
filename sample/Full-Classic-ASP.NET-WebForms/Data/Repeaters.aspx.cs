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
    public partial class RepeatersPage : BasePage
    {
        private int created;

        protected void Page_Load(object sender, EventArgs e)
        {
            if (!IsPostBack)
            {
                rptProducts.DataSource = SampleData.Products.Take(4);
                rptProducts.DataBind();
                BindList();
                dlFlow.DataSource = new[] { "alpha", "beta", "gamma" };
                dlFlow.DataBind();
            }
            Log("Repeater items created: {0}", created);
        }

        private void BindList()
        {
            dlProducts.DataSource = SampleData.Products.Take(5).ToList();
            dlProducts.DataBind();
        }

        protected void rptProducts_ItemCreated(object sender, RepeaterItemEventArgs e)
        {
            created++;
        }

        protected void rptProducts_ItemDataBound(object sender, RepeaterItemEventArgs e)
        {
            if (e.Item.ItemType == ListItemType.Item || e.Item.ItemType == ListItemType.AlternatingItem)
            {
                Product product = (Product)e.Item.DataItem;
                ((Label)e.Item.FindControl("lblNote")).Text = product.Stock == 0 ? "(sold out)" : "(" + product.Stock + " left)";
            }
        }

        protected void rptProducts_ItemCommand(object source, RepeaterCommandEventArgs e)
        {
            lblPicked.Text = string.Format("{0} item {1}, product {2}", e.CommandName, e.Item.ItemIndex, e.CommandArgument);
        }

        protected void dlProducts_ItemCommand(object source, DataListCommandEventArgs e)
        {
            Log("DataList command: {0} on key {1}", e.CommandName, dlProducts.DataKeys[e.Item.ItemIndex]);
            if (e.CommandName == "Select")
                BindList();
        }

        protected void dlProducts_EditCommand(object source, DataListCommandEventArgs e)
        {
            dlProducts.EditItemIndex = e.Item.ItemIndex;
            BindList();
        }

        protected void dlProducts_CancelCommand(object source, DataListCommandEventArgs e)
        {
            dlProducts.EditItemIndex = -1;
            BindList();
        }

        protected void dlProducts_UpdateCommand(object source, DataListCommandEventArgs e)
        {
            int id = (int)dlProducts.DataKeys[e.Item.ItemIndex];
            SampleData.Products.First(p => p.Id == id).Name = ((TextBox)e.Item.FindControl("txtName")).Text;
            dlProducts.EditItemIndex = -1;
            BindList();
            lblPicked.Text = "Saved product " + id;
        }
    }
}
