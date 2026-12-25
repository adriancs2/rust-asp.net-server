<%@ Page Title="Inline expressions" Language="C#" MasterPageFile="~/Site.Master" AutoEventWireup="true" CodeBehind="Expressions.aspx.cs" Inherits="ClassASPNET.ExpressionsPage" %>
<asp:Content ID="Body" ContentPlaceHolderID="MainContent" runat="server">
<div class="cols">
    <div class="card">
        <h2><i class="fa-solid fa-terminal"></i> Code blocks</h2>
        <p>Response.Write: <%= Greeting("page") %></p>
        <p>Encoded: <%: "<b>" + Greeting("encoder") + "</b>" %></p>
        <p>Arithmetic: <%= 6 * 7 %>, <%= Numbers.Length > 3 ? "many" : "few" %>, <%= string.Format("{0:N2}", 1234.5) %></p>
        <ul>
        <% for (int i = 0; i < Numbers.Length; i++) { %>
            <li>Number <%= Numbers[i] %><% if (Numbers[i] % 2 == 0) { %> is even<% } else { %> is odd<% } %></li>
        <% } %>
        </ul>
        <% foreach (string name in Names) { %><span class="tag"><%: name %></span> <% } %>
        <%-- This server comment is never sent. --%>
        <!-- This client comment is sent. -->
    </div>
    <div class="card">
        <h2><i class="fa-solid fa-dollar-sign"></i> Expression builders</h2>
        <p>App setting: <asp:Literal ID="litCompany" runat="server" Text="<%$ AppSettings:CompanyName %>" /></p>
        <p>Resource: <asp:Literal ID="litWelcome" runat="server" Text="<%$ Resources:Texts, Welcome %>" /></p>
    </div>
    <div class="card">
        <h2><i class="fa-solid fa-hashtag"></i> Data binding expressions</h2>
        <p>Method: <%# Greeting("binding") %></p>
        <p><asp:Label ID="lblBound" runat="server" Text='<%# "Total " + Numbers.Sum() %>' ToolTip='<%# Names[0] %>' Visible='<%# Numbers.Length > 0 %>' /></p>
        <asp:Button ID="btnBind" runat="server" Text="Post back" />
    </div>
</div>
</asp:Content>
