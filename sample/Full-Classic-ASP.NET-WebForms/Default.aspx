<%@ Page Title="Dashboard" Language="C#" MasterPageFile="~/Site.Master" AutoEventWireup="true" CodeBehind="Default.aspx.cs" Inherits="ClassASPNET.DefaultPage" %>
<asp:Content ID="Body" ContentPlaceHolderID="MainContent" runat="server">
<div class="stats">
    <div class="stat"><strong><asp:Label ID="lblProducts" runat="server" /></strong><span>Products</span></div>
    <div class="stat"><strong><asp:Label ID="lblValue" runat="server" /></strong><span>Stock value</span></div>
    <div class="stat"><strong><asp:Label ID="lblLow" runat="server" /></strong><span>Low on stock</span></div>
    <div class="stat"><strong><asp:Label ID="lblEmployees" runat="server" /></strong><span>Employees</span></div>
</div>
<div class="cols">
    <div class="card">
        <h2><i class="fa-solid fa-boxes-stacked"></i> Low on stock</h2>
        <asp:GridView ID="gvLow" runat="server" AutoGenerateColumns="false" CssClass="table" GridLines="None" UseAccessibleHeader="true">
            <Columns>
                <asp:BoundField DataField="Name" HeaderText="Product" />
                <asp:BoundField DataField="Category" HeaderText="Category" />
                <asp:BoundField DataField="Stock" HeaderText="In stock" ItemStyle-CssClass="num" HeaderStyle-CssClass="num" />
            </Columns>
        </asp:GridView>
    </div>
    <div class="card">
        <h2><i class="fa-solid fa-users"></i> Team</h2>
        <asp:Repeater ID="rptTeam" runat="server">
            <HeaderTemplate><table class="table"><tr><th>Name</th><th>Department</th><th class="num">Rating</th></tr></HeaderTemplate>
            <ItemTemplate><tr><td><%# Eval("FullName") %></td><td><span class="tag"><%# Eval("Department") %></span></td><td class="num"><%# Eval("Rating", "{0:0.0}") %></td></tr></ItemTemplate>
            <FooterTemplate></table></FooterTemplate>
        </asp:Repeater>
    </div>
</div>
</asp:Content>
