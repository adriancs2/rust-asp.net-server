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
    public partial class LegacyPage : BasePage
    {
        private string SortColumn
        {
            get { return (string)ViewState["Sort"] ?? "Id"; }
            set { ViewState["Sort"] = value; }
        }

        protected void Page_Load(object sender, EventArgs e)
        {
            if (!IsPostBack)
                BindGrid();
        }

        private void BindGrid()
        {
            dgProducts.DataSource = new ProductRepository().GetProducts(SortColumn, 0, 0);
            dgProducts.DataBind();
        }

        protected void dgProducts_PageIndexChanged(object source, DataGridPageChangedEventArgs e)
        {
            dgProducts.CurrentPageIndex = e.NewPageIndex;
            BindGrid();
        }

        protected void dgProducts_SortCommand(object source, DataGridSortCommandEventArgs e)
        {
            SortColumn = e.SortExpression;
            BindGrid();
        }

        protected void dgProducts_ItemDataBound(object sender, DataGridItemEventArgs e)
        {
            if (e.Item.ItemType == ListItemType.Footer)
                e.Item.Cells[2].Text = "Page " + (dgProducts.CurrentPageIndex + 1);
        }

        protected void dgProducts_ItemCommand(object source, DataGridCommandEventArgs e)
        {
            Log("DataGrid command: {0}", e.CommandName);
            if (e.CommandName == "Select")
                lblLegacy.Text = "Selected " + e.Item.Cells[1].Text + ", key " + dgProducts.DataKeys[e.Item.ItemIndex];
        }

        protected void dgProducts_EditCommand(object source, DataGridCommandEventArgs e)
        {
            dgProducts.EditItemIndex = e.Item.ItemIndex;
            BindGrid();
        }

        protected void dgProducts_CancelCommand(object source, DataGridCommandEventArgs e)
        {
            dgProducts.EditItemIndex = -1;
            BindGrid();
        }

        protected void dgProducts_UpdateCommand(object source, DataGridCommandEventArgs e)
        {
            int id = (int)dgProducts.DataKeys[e.Item.ItemIndex];
            Product product = SampleData.Products.Single(p => p.Id == id);
            product.Name = ((TextBox)e.Item.Cells[1].Controls[0]).Text;
            product.Stock = int.Parse(((TextBox)e.Item.FindControl("txtStock")).Text);
            dgProducts.EditItemIndex = -1;
            BindGrid();
            lblLegacy.Text = "Saved " + product.Name;
        }

        protected void dgProducts_DeleteCommand(object source, DataGridCommandEventArgs e)
        {
            int id = (int)dgProducts.DataKeys[e.Item.ItemIndex];
            SampleData.Products.RemoveAll(p => p.Id == id);
            BindGrid();
            lblLegacy.Text = "Deleted " + id;
        }
    }
}
