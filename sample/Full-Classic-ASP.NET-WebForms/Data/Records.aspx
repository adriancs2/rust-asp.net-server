<%@ Page Title="DetailsView and FormView" Language="C#" MasterPageFile="~/Site.Master" AutoEventWireup="true" CodeBehind="Records.aspx.cs" Inherits="ClassASPNET.RecordsPage" %>
<asp:Content ID="Body" ContentPlaceHolderID="MainContent" runat="server">
<asp:ObjectDataSource ID="odsProducts" runat="server" TypeName="ClassASPNET.ProductRepository" DataObjectTypeName="ClassASPNET.Product" SelectMethod="GetAll" UpdateMethod="UpdateProduct" InsertMethod="InsertProduct" DeleteMethod="DeleteProduct" />
<asp:ObjectDataSource ID="odsProduct" runat="server" TypeName="ClassASPNET.ProductRepository" SelectMethod="GetProduct">
    <SelectParameters><asp:QueryStringParameter Name="id" QueryStringField="id" Type="Int32" DefaultValue="1" /></SelectParameters>
</asp:ObjectDataSource>
<div class="cols">
    <div class="card">
        <h2><i class="fa-regular fa-id-card"></i> DetailsView</h2>
        <asp:DetailsView ID="dvProduct" runat="server" DataSourceID="odsProducts" DataKeyNames="Id" AllowPaging="true" AutoGenerateRows="false" CssClass="table" HeaderText="Product" FooterText="End of record" GridLines="None" OnItemUpdated="dvProduct_ItemUpdated" OnItemInserted="dvProduct_ItemInserted" OnItemDeleted="dvProduct_ItemDeleted" OnModeChanged="dvProduct_ModeChanged">
            <Fields>
                <asp:BoundField DataField="Id" HeaderText="Id" ReadOnly="true" InsertVisible="false" />
                <asp:BoundField DataField="Name" HeaderText="Name" />
                <asp:BoundField DataField="Category" HeaderText="Category" />
                <asp:BoundField DataField="Price" HeaderText="Price" DataFormatString="{0:0.00}" ApplyFormatInEditMode="true" />
                <asp:BoundField DataField="Stock" HeaderText="Stock" />
                <asp:CheckBoxField DataField="Discontinued" HeaderText="Discontinued" />
                <asp:CommandField ShowEditButton="true" ShowInsertButton="true" ShowDeleteButton="true" ButtonType="Button" />
            </Fields>
            <PagerSettings Mode="NextPreviousFirstLast" />
        </asp:DetailsView>
    </div>
    <div class="card">
        <h2><i class="fa-regular fa-file-lines"></i> FormView</h2>
        <asp:FormView ID="fvProduct" runat="server" DataSourceID="odsProducts" DataKeyNames="Id" AllowPaging="true" OnItemUpdated="fvProduct_ItemUpdated" OnItemCommand="fvProduct_ItemCommand" RenderOuterTable="true">
            <HeaderTemplate><h3>One product</h3></HeaderTemplate>
            <ItemTemplate>
                <p><strong><%# Eval("Name") %></strong>, <%# Eval("Price", "{0:C}") %></p>
                <p>Released <%# Eval("Released", "{0:d MMM yyyy}") %></p>
                <asp:Button ID="btnEdit" runat="server" Text="Edit" CommandName="Edit" />
                <asp:Button ID="btnNew" runat="server" Text="New" CommandName="New" CssClass="btn-plain" />
            </ItemTemplate>
            <EditItemTemplate>
                <asp:TextBox ID="txtName" runat="server" Text='<%# Bind("Name") %>' />
                <asp:TextBox ID="txtPrice" runat="server" Text='<%# Bind("Price", "{0:0.00}") %>' />
                <asp:TextBox ID="txtCategory" runat="server" Text='<%# Bind("Category") %>' />
                <asp:CheckBox ID="chkGone" runat="server" Checked='<%# Bind("Discontinued") %>' Text="Discontinued" />
                <asp:Button ID="btnUpdate" runat="server" Text="Update" CommandName="Update" />
                <asp:Button ID="btnCancel" runat="server" Text="Cancel" CommandName="Cancel" CssClass="btn-plain" />
            </EditItemTemplate>
            <InsertItemTemplate>
                <asp:TextBox ID="txtName" runat="server" Text='<%# Bind("Name") %>' />
                <asp:TextBox ID="txtCategory" runat="server" Text='<%# Bind("Category") %>' />
                <asp:Button ID="btnInsert" runat="server" Text="Insert" CommandName="Insert" />
                <asp:Button ID="btnCancel" runat="server" Text="Cancel" CommandName="Cancel" CssClass="btn-plain" />
            </InsertItemTemplate>
        </asp:FormView>
    </div>
    <div class="card">
        <h2><i class="fa-solid fa-magnifying-glass"></i> By query string</h2>
        <asp:DetailsView ID="dvQuery" runat="server" DataSourceID="odsProduct" CssClass="table" GridLines="None" />
        <p><asp:HyperLink ID="lnkFive" runat="server" NavigateUrl="~/Data/Records.aspx?id=5">Show product 5</asp:HyperLink></p>
    </div>
</div>
<asp:Label ID="lblRecord" runat="server" CssClass="result" Text="No change yet." />
</asp:Content>
