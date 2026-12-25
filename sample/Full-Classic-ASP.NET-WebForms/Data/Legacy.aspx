<%@ Page Title="DataGrid" Language="C#" MasterPageFile="~/Site.Master" AutoEventWireup="true" CodeBehind="Legacy.aspx.cs" Inherits="ClassASPNET.LegacyPage" %>
<asp:Content ID="Body" ContentPlaceHolderID="MainContent" runat="server">
<div class="card">
    <asp:DataGrid ID="dgProducts" runat="server" AutoGenerateColumns="false" DataKeyField="Id" CssClass="table" GridLines="Horizontal" AllowPaging="true" PageSize="4" AllowSorting="true" ShowFooter="true"
        OnPageIndexChanged="dgProducts_PageIndexChanged" OnSortCommand="dgProducts_SortCommand" OnItemCommand="dgProducts_ItemCommand" OnEditCommand="dgProducts_EditCommand" OnCancelCommand="dgProducts_CancelCommand" OnUpdateCommand="dgProducts_UpdateCommand" OnDeleteCommand="dgProducts_DeleteCommand" OnItemDataBound="dgProducts_ItemDataBound">
        <HeaderStyle Font-Bold="true" /><AlternatingItemStyle CssClass="alt" /><SelectedItemStyle CssClass="selected" /><PagerStyle Mode="NumericPages" HorizontalAlign="Left" CssClass="pager" />
        <Columns>
            <asp:BoundColumn DataField="Id" HeaderText="Id" ReadOnly="true" SortExpression="Id" />
            <asp:BoundColumn DataField="Name" HeaderText="Name" SortExpression="Name" FooterText="Footer" />
            <asp:BoundColumn DataField="Price" HeaderText="Price" DataFormatString="{0:C}" ReadOnly="true" />
            <asp:TemplateColumn HeaderText="Stock"><ItemTemplate><%# Eval("Stock") %></ItemTemplate><EditItemTemplate><asp:TextBox ID="txtStock" runat="server" Text='<%# Eval("Stock") %>' Columns="4" /></EditItemTemplate></asp:TemplateColumn>
            <asp:HyperLinkColumn DataNavigateUrlField="Id" DataNavigateUrlFormatString="Records.aspx?id={0}" Text="Open" HeaderText="Link" />
            <asp:ButtonColumn Text="Select" CommandName="Select" />
            <asp:EditCommandColumn EditText="Edit" UpdateText="Save" CancelText="Cancel" />
            <asp:ButtonColumn Text="Delete" CommandName="Delete" ButtonType="PushButton" />
        </Columns>
    </asp:DataGrid>
    <asp:Label ID="lblLegacy" runat="server" CssClass="result" Text="Nothing chosen." />
</div>
</asp:Content>
