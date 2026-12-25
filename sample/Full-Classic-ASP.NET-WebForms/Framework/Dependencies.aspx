<%@ Page Title="Dynamic dependencies" Language="C#" MasterPageFile="~/Site.Master" AutoEventWireup="true" CodeBehind="Dependencies.aspx.cs" Inherits="ClassASPNET.DependenciesPage" %>
<asp:Content ID="Body" ContentPlaceHolderID="MainContent" runat="server">
<div class="card">
    <h2>Interactive Dependency Test</h2>
    <p>Calls compiled C# .NET Framework 4.8 class libraries (<code>SampleDependency1.dll</code> and <code>SampleDependency2.dll</code>) loaded dynamically from <code>bin\</code> on first use.</p>
    <div style="display:flex;gap:12px;flex-wrap:wrap;align-items:flex-end;margin:12px 0;">
        <div>
            <asp:Label ID="lblCustomer" runat="server" AssociatedControlID="txtCustomer" Text="Customer:" /><br />
            <asp:TextBox ID="txtCustomer" runat="server" Text="Alice" />
        </div>
        <div>
            <asp:Label ID="lblQty" runat="server" AssociatedControlID="txtQty" Text="Quantity:" /><br />
            <asp:TextBox ID="txtQty" runat="server" Text="3" />
        </div>
        <div>
            <asp:Label ID="lblFib" runat="server" AssociatedControlID="txtFib" Text="Fibonacci N:" /><br />
            <asp:TextBox ID="txtFib" runat="server" Text="10" />
        </div>
        <div>
            <asp:Button ID="btnRun" runat="server" Text="Run Dependency Demo" CssClass="btn primary" OnClick="btnRun_Click" />
        </div>
    </div>
    <asp:Label ID="lblSummary" runat="server" />
</div>
<div class="card">
    <h2>Detailed Results</h2>
    <asp:GridView ID="gvResults" runat="server" CssClass="table" GridLines="None" AutoGenerateColumns="false">
        <Columns>
            <asp:BoundField DataField="Key" HeaderText="Feature / Dependency" />
            <asp:BoundField DataField="Value" HeaderText="Result" />
        </Columns>
    </asp:GridView>
</div>
</asp:Content>
