<%@ Page Title="Containers" Language="C#" MasterPageFile="~/Site.Master" AutoEventWireup="true" CodeBehind="Containers.aspx.cs" Inherits="ClassASPNET.ContainersPage" %>
<asp:Content ID="Body" ContentPlaceHolderID="MainContent" runat="server">
<div class="cols">
    <div class="card">
        <h2><i class="fa-regular fa-square"></i> Panel</h2>
        <asp:Panel ID="pnlForm" runat="server" DefaultButton="btnPanel" CssClass="box">
            <asp:TextBox ID="txtPanel" runat="server" /> <asp:Button ID="btnPanel" runat="server" Text="Default button" OnClick="btnPanel_Click" />
        </asp:Panel>
        <asp:Panel ID="pnlGroup" runat="server" GroupingText="Grouped fields" HorizontalAlign="Center">Text in a fieldset</asp:Panel>
        <asp:Panel ID="pnlScroll" runat="server" ScrollBars="Vertical" Height="60px" Width="200px" Direction="LeftToRight" Wrap="false">Scrolling content</asp:Panel>
        <asp:CheckBox ID="chkShow" runat="server" Text="Show the grouped panel" Checked="true" AutoPostBack="true" OnCheckedChanged="chkShow_CheckedChanged" />
    </div>
    <div class="card">
        <h2><i class="fa-regular fa-clone"></i> MultiView</h2>
        <asp:MultiView ID="mvSteps" runat="server" ActiveViewIndex="0" OnActiveViewChanged="mvSteps_ActiveViewChanged">
            <asp:View ID="vwOne" runat="server" OnActivate="View_Activate" OnDeactivate="View_Deactivate">
                <p>This is the first view.</p>
                <asp:Button ID="btnNextView" runat="server" Text="Next" CommandName="NextView" />
            </asp:View>
            <asp:View ID="vwTwo" runat="server" OnActivate="View_Activate" OnDeactivate="View_Deactivate">
                <p>This is the second view.</p>
                <asp:Button ID="btnPrevView" runat="server" Text="Previous" CommandName="PrevView" />
                <asp:Button ID="btnJump" runat="server" Text="Jump to third" CommandName="SwitchViewByID" CommandArgument="vwThree" />
            </asp:View>
            <asp:View ID="vwThree" runat="server" OnActivate="View_Activate" OnDeactivate="View_Deactivate">
                <p>This is the third view.</p>
                <asp:Button ID="btnFirst" runat="server" Text="First" CommandName="SwitchViewByIndex" CommandArgument="0" />
            </asp:View>
        </asp:MultiView>
    </div>
    <div class="card">
        <h2><i class="fa-solid fa-table-cells"></i> Table</h2>
        <asp:Table ID="tblPlan" runat="server" CssClass="table" Caption="Release plan" CellPadding="4" CellSpacing="0" GridLines="Both">
            <asp:TableHeaderRow ID="thrPlan" runat="server"><asp:TableHeaderCell Scope="Column">Phase</asp:TableHeaderCell><asp:TableHeaderCell>Weeks</asp:TableHeaderCell></asp:TableHeaderRow>
            <asp:TableRow runat="server"><asp:TableCell>Design</asp:TableCell><asp:TableCell HorizontalAlign="Right">3</asp:TableCell></asp:TableRow>
            <asp:TableRow runat="server"><asp:TableCell ColumnSpan="2" VerticalAlign="Top" Wrap="false">Merged cell</asp:TableCell></asp:TableRow>
            <asp:TableFooterRow runat="server"><asp:TableCell Text="Total" /><asp:TableCell>3</asp:TableCell></asp:TableFooterRow>
        </asp:Table>
    </div>
    <div class="card">
        <h2><i class="fa-solid fa-puzzle-piece"></i> PlaceHolder and dynamic controls</h2>
        <asp:PlaceHolder ID="phDynamic" runat="server" />
        <asp:Button ID="btnAddRow" runat="server" Text="Add a field" OnClick="btnAddRow_Click" />
        <asp:Label ID="lblDynamic" runat="server" CssClass="result" EnableViewState="false" />
    </div>
</div>
</asp:Content>
