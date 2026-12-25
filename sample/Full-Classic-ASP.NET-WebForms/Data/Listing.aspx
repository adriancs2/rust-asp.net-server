<%@ Page Title="ListView and DataPager" Language="C#" MasterPageFile="~/Site.Master" AutoEventWireup="true" CodeBehind="Listing.aspx.cs" Inherits="ClassASPNET.ListingPage" %>
<asp:Content ID="Body" ContentPlaceHolderID="MainContent" runat="server">
<div class="card">
    <h2><i class="fa-solid fa-list"></i> ListView with DataPager</h2>
    <asp:ListView ID="lvProducts" runat="server" DataSourceID="odsList" DataKeyNames="Id" ItemPlaceholderID="itemPlaceholder" InsertItemPosition="LastItem" OnItemInserting="lvProducts_ItemInserting" OnItemInserted="lvProducts_ItemInserted" OnItemCommand="lvProducts_ItemCommand" OnSelectedIndexChanged="lvProducts_SelectedIndexChanged" OnItemUpdated="lvProducts_ItemUpdated" OnItemDataBound="lvProducts_ItemDataBound" OnSorting="lvProducts_Sorting">
        <LayoutTemplate>
            <p><asp:LinkButton ID="lnkSort" runat="server" Text="Sort by price" CommandName="Sort" CommandArgument="Price" /></p>
            <table class="table"><thead><tr><th>Name</th><th>Price</th><th></th></tr></thead><tbody><asp:PlaceHolder ID="itemPlaceholder" runat="server" /></tbody></table>
        </LayoutTemplate>
        <ItemTemplate><tr><td><asp:Label ID="lblName" runat="server" Text='<%# Eval("Name") %>' /></td><td><%# Eval("Price", "{0:C}") %></td><td><asp:LinkButton ID="lnkSelect" runat="server" Text="Select" CommandName="Select" /> <asp:LinkButton ID="lnkEdit" runat="server" Text="Edit" CommandName="Edit" /></td></tr></ItemTemplate>
        <AlternatingItemTemplate><tr class="alt"><td><asp:Label ID="lblName" runat="server" Text='<%# Eval("Name") %>' /></td><td><%# Eval("Price", "{0:C}") %></td><td><asp:LinkButton ID="lnkSelect" runat="server" Text="Select" CommandName="Select" /></td></tr></AlternatingItemTemplate>
        <SelectedItemTemplate><tr class="selected"><td><asp:Label ID="lblName" runat="server" Text='<%# Eval("Name") %>' /></td><td><%# Eval("Price", "{0:C}") %></td><td>Selected</td></tr></SelectedItemTemplate>
        <EditItemTemplate><tr><td><asp:TextBox ID="txtName" runat="server" Text='<%# Bind("Name") %>' /></td><td><asp:TextBox ID="txtPrice" runat="server" Text='<%# Bind("Price") %>' Columns="6" /></td><td><asp:LinkButton ID="lnkUpdate" runat="server" Text="Update" CommandName="Update" /> <asp:LinkButton ID="lnkCancel" runat="server" Text="Cancel" CommandName="Cancel" /></td></tr></EditItemTemplate>
        <InsertItemTemplate><tr><td><asp:TextBox ID="txtNew" runat="server" Text='<%# Bind("Name") %>' placeholder="New product" /></td><td><asp:TextBox ID="txtNewPrice" runat="server" Text='<%# Bind("Price") %>' Columns="6" /></td><td><asp:LinkButton ID="lnkInsert" runat="server" Text="Insert" CommandName="Insert" /></td></tr></InsertItemTemplate>
        <EmptyDataTemplate>No products.</EmptyDataTemplate>
    </asp:ListView>
    <asp:DataPager ID="dpProducts" runat="server" PagedControlID="lvProducts" PageSize="4">
        <Fields>
            <asp:NextPreviousPagerField ShowFirstPageButton="true" ShowNextPageButton="false" ShowPreviousPageButton="true" />
            <asp:NumericPagerField ButtonCount="3" CurrentPageLabelCssClass="tag" />
            <asp:NextPreviousPagerField ShowLastPageButton="true" ShowPreviousPageButton="false" ButtonType="Button" />
            <asp:TemplatePagerField><PagerTemplate> Rows <%# Container.StartRowIndex + 1 %> to <%# Math.Min(Container.StartRowIndex + Container.MaximumRows, Container.TotalRowCount) %> of <%# Container.TotalRowCount %></PagerTemplate></asp:TemplatePagerField>
        </Fields>
    </asp:DataPager>
    <asp:ObjectDataSource ID="odsList" runat="server" TypeName="ClassASPNET.ProductRepository" DataObjectTypeName="ClassASPNET.Product" SelectMethod="GetProducts" SelectCountMethod="CountProducts" UpdateMethod="UpdateProduct" InsertMethod="InsertProduct" EnablePaging="true" SortParameterName="sortExpression" />
    <asp:Label ID="lblList" runat="server" CssClass="result" Text="Nothing selected." />
</div>
<div class="card">
    <h2><i class="fa-solid fa-table-cells"></i> Grouped tiles</h2>
    <asp:ListView ID="lvTiles" runat="server" GroupItemCount="3">
        <LayoutTemplate><div><asp:PlaceHolder ID="groupPlaceholder" runat="server" /></div></LayoutTemplate>
        <GroupTemplate><div class="gallery"><asp:PlaceHolder ID="itemPlaceholder" runat="server" /></div></GroupTemplate>
        <GroupSeparatorTemplate><hr /></GroupSeparatorTemplate>
        <ItemTemplate><div class="tile"><strong><%# Eval("FullName") %></strong><%# Eval("Department") %></div></ItemTemplate>
        <ItemSeparatorTemplate><span hidden></span></ItemSeparatorTemplate>
        <EmptyItemTemplate><div class="tile">Vacant</div></EmptyItemTemplate>
    </asp:ListView>
</div>
</asp:Content>
