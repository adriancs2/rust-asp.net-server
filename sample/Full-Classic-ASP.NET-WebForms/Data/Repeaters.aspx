<%@ Page Title="Repeater and DataList" Language="C#" MasterPageFile="~/Site.Master" AutoEventWireup="true" CodeBehind="Repeaters.aspx.cs" Inherits="ClassASPNET.RepeatersPage" %>
<asp:Content ID="Body" ContentPlaceHolderID="MainContent" runat="server">
<div class="cols">
    <div class="card">
        <h2><i class="fa-solid fa-repeat"></i> Repeater</h2>
        <asp:Repeater ID="rptProducts" runat="server" OnItemCommand="rptProducts_ItemCommand" OnItemCreated="rptProducts_ItemCreated" OnItemDataBound="rptProducts_ItemDataBound">
            <HeaderTemplate><ul></HeaderTemplate>
            <ItemTemplate><li><%# Container.ItemIndex + 1 %>. <%# DataBinder.Eval(Container.DataItem, "Name") %> <asp:LinkButton ID="lnkPick" runat="server" Text="Pick" CommandName="Pick" CommandArgument='<%# Eval("Id") %>' /> <asp:Label ID="lblNote" runat="server" /></li></ItemTemplate>
            <AlternatingItemTemplate><li><em><%# Eval("Name").ToString().ToUpper() %></em> <asp:LinkButton ID="lnkPick" runat="server" Text="Pick" CommandName="Pick" CommandArgument='<%# Eval("Id") %>' /> <asp:Label ID="lblNote" runat="server" /></li></AlternatingItemTemplate>
            <SeparatorTemplate><li aria-hidden="true">&middot;</li></SeparatorTemplate>
            <FooterTemplate></ul></FooterTemplate>
        </asp:Repeater>
    </div>
    <div class="card">
        <h2><i class="fa-solid fa-table-cells-large"></i> DataList</h2>
        <asp:DataList ID="dlProducts" runat="server" DataKeyField="Id" RepeatColumns="2" RepeatDirection="Horizontal" CellPadding="6" OnItemCommand="dlProducts_ItemCommand" OnEditCommand="dlProducts_EditCommand" OnCancelCommand="dlProducts_CancelCommand" OnUpdateCommand="dlProducts_UpdateCommand">
            <HeaderTemplate>Products</HeaderTemplate>
            <ItemTemplate><strong><%# Eval("Name") %></strong><br /><%# Eval("Price", "{0:C}") %><br /><asp:LinkButton ID="lnkSelect" runat="server" Text="Select" CommandName="Select" /> <asp:LinkButton ID="lnkEdit" runat="server" Text="Edit" CommandName="Edit" /></ItemTemplate>
            <SelectedItemTemplate><strong><%# Eval("Name") %></strong> is selected</SelectedItemTemplate>
            <EditItemTemplate><asp:TextBox ID="txtName" runat="server" Text='<%# Eval("Name") %>' /> <asp:LinkButton ID="lnkSave" runat="server" Text="Save" CommandName="Update" /> <asp:LinkButton ID="lnkCancel" runat="server" Text="Cancel" CommandName="Cancel" /></EditItemTemplate>
            <SelectedItemStyle BackColor="#E2F0EF" />
            <FooterTemplate>End</FooterTemplate>
        </asp:DataList>
        <asp:DataList ID="dlFlow" runat="server" RepeatLayout="Flow" RepeatDirection="Horizontal"><ItemTemplate><span class="tag"><%# Container.DataItem %></span></ItemTemplate></asp:DataList>
    </div>
</div>
<asp:Label ID="lblPicked" runat="server" CssClass="result" Text="Nothing picked." />
</asp:Content>
