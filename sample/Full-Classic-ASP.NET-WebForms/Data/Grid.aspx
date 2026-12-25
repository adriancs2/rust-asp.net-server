<%@ Page Title="GridView" Language="C#" MasterPageFile="~/Site.Master" AutoEventWireup="true" CodeBehind="Grid.aspx.cs" Inherits="ClassASPNET.GridPage" %>
<asp:Content ID="Body" ContentPlaceHolderID="MainContent" runat="server">
<div class="card">
    <h2><i class="fa-solid fa-table"></i> Products</h2>
    <asp:GridView ID="gvProducts" runat="server" DataSourceID="odsProducts" DataKeyNames="Id" AutoGenerateColumns="false" CssClass="table" GridLines="None"
        AllowPaging="true" AllowSorting="true" PageSize="5" ShowFooter="true" Caption="Products from an ObjectDataSource" EmptyDataText="No products."
        OnRowDataBound="gvProducts_RowDataBound" OnRowCommand="gvProducts_RowCommand" OnSelectedIndexChanged="gvProducts_SelectedIndexChanged"
        OnRowUpdating="gvProducts_RowUpdating" OnRowUpdated="gvProducts_RowUpdated" OnRowDeleted="gvProducts_RowDeleted" OnSorting="gvProducts_Sorting" OnPageIndexChanging="gvProducts_PageIndexChanging">
        <AlternatingRowStyle CssClass="alt" />
        <SelectedRowStyle CssClass="selected" />
        <PagerStyle CssClass="pager" />
        <PagerSettings Mode="NumericFirstLast" PageButtonCount="3" FirstPageText="First" LastPageText="Last" />
        <Columns>
            <asp:BoundField DataField="Id" HeaderText="Id" ReadOnly="true" InsertVisible="false" SortExpression="Id" />
            <asp:TemplateField HeaderText="Name" SortExpression="Name">
                <ItemTemplate><asp:Label ID="lblName" runat="server" Text='<%# Eval("Name") %>' /></ItemTemplate>
                <EditItemTemplate><asp:TextBox ID="txtName" runat="server" Text='<%# Bind("Name") %>' /></EditItemTemplate>
                <FooterTemplate><asp:Label ID="lblTotal" runat="server" /></FooterTemplate>
            </asp:TemplateField>
            <asp:BoundField DataField="Category" HeaderText="Category" SortExpression="Category" />
            <asp:BoundField DataField="Price" HeaderText="Price" DataFormatString="{0:C}" SortExpression="Price" ItemStyle-CssClass="num" />
            <asp:BoundField DataField="Stock" HeaderText="Stock" SortExpression="Stock" ItemStyle-HorizontalAlign="Right" />
            <asp:CheckBoxField DataField="Discontinued" HeaderText="Discontinued" />
            <asp:HyperLinkField DataNavigateUrlFields="Id" DataNavigateUrlFormatString="~/Data/Records.aspx?id={0}" Text="Open" HeaderText="Link" />
            <asp:ButtonField CommandName="Restock" Text="Restock" ButtonType="Link" />
            <asp:CommandField ShowSelectButton="true" ShowEditButton="true" ShowDeleteButton="true" />
        </Columns>
    </asp:GridView>
    <asp:ObjectDataSource ID="odsProducts" runat="server" TypeName="ClassASPNET.ProductRepository" DataObjectTypeName="ClassASPNET.Product"
        SelectMethod="GetProducts" SelectCountMethod="CountProducts" UpdateMethod="UpdateProduct" DeleteMethod="DeleteProduct"
        EnablePaging="true" SortParameterName="sortExpression" />
    <asp:Label ID="lblGrid" runat="server" CssClass="result" Text="Select, edit or sort a row." />
</div>
<div class="cols">
    <div class="card">
        <h2><i class="fa-solid fa-wand-magic-sparkles"></i> Generated columns</h2>
        <asp:GridView ID="gvAuto" runat="server" AllowPaging="true" PageSize="3" OnPageIndexChanging="gvAuto_PageIndexChanging" CellPadding="4" ForeColor="#333333" HeaderStyle-BackColor="#E2F0EF" />
    </div>
    <div class="card">
        <h2><i class="fa-regular fa-folder-open"></i> Empty data</h2>
        <asp:GridView ID="gvEmpty" runat="server" ShowHeaderWhenEmpty="true" AutoGenerateColumns="false" CssClass="table">
            <Columns><asp:BoundField DataField="Name" HeaderText="Name" /><asp:ImageField DataImageUrlField="Name" HeaderText="Picture" /></Columns>
            <EmptyDataTemplate>Nothing to show here.</EmptyDataTemplate>
        </asp:GridView>
    </div>
</div>
</asp:Content>
