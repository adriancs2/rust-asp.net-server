<%@ Page Title="Lists and choices" Language="C#" MasterPageFile="~/Site.Master" AutoEventWireup="true" CodeBehind="Lists.aspx.cs" Inherits="ClassASPNET.ListsPage" %>
<asp:Content ID="Body" ContentPlaceHolderID="MainContent" runat="server">
<div class="cols">
    <div class="card">
        <h2><i class="fa-solid fa-caret-down"></i> DropDownList and ListBox</h2>
        <div class="field"><asp:Label ID="lblCity" runat="server" AssociatedControlID="ddlCity" Text="City" />
            <asp:DropDownList ID="ddlCity" runat="server" AutoPostBack="true" OnSelectedIndexChanged="Any_SelectedIndexChanged">
                <asp:ListItem Value="">Choose a city</asp:ListItem>
                <asp:ListItem Value="kul">Kuala Lumpur</asp:ListItem>
                <asp:ListItem Value="sin" Selected="True">Singapore</asp:ListItem>
                <asp:ListItem Value="lon" Enabled="false">London</asp:ListItem>
                <asp:ListItem Value="osl" Text="Oslo" data-region="north" />
            </asp:DropDownList></div>
        <div class="field"><asp:Label ID="lblProduct" runat="server" AssociatedControlID="ddlProduct" Text="Product (data bound)" />
            <asp:DropDownList ID="ddlProduct" runat="server" DataTextField="Name" DataValueField="Id" DataTextFormatString="Item: {0}" AppendDataBoundItems="true">
                <asp:ListItem Value="0">None</asp:ListItem>
            </asp:DropDownList></div>
        <div class="field"><asp:Label ID="lblSkills" runat="server" AssociatedControlID="lstSkills" Text="Skills" />
            <asp:ListBox ID="lstSkills" runat="server" SelectionMode="Multiple" Rows="5" OnSelectedIndexChanged="Any_SelectedIndexChanged">
                <asp:ListItem>C#</asp:ListItem><asp:ListItem>Rust</asp:ListItem><asp:ListItem>SQL</asp:ListItem><asp:ListItem>HTML</asp:ListItem>
            </asp:ListBox></div>
    </div>
    <div class="card">
        <h2><i class="fa-solid fa-square-check"></i> CheckBox and CheckBoxList</h2>
        <p><asp:CheckBox ID="chkNews" runat="server" Text="Send me news" Checked="true" OnCheckedChanged="Any_CheckedChanged" /></p>
        <p><asp:CheckBox ID="chkLeft" runat="server" Text="Label on the left" TextAlign="Left" CssClass="check" AutoPostBack="true" OnCheckedChanged="Any_CheckedChanged" /></p>
        <asp:CheckBoxList ID="cblDays" runat="server" RepeatColumns="3" RepeatDirection="Horizontal" OnSelectedIndexChanged="Any_SelectedIndexChanged">
            <asp:ListItem Selected="True">Mon</asp:ListItem><asp:ListItem>Tue</asp:ListItem><asp:ListItem>Wed</asp:ListItem><asp:ListItem>Thu</asp:ListItem><asp:ListItem Enabled="false">Fri</asp:ListItem>
        </asp:CheckBoxList>
        <asp:CheckBoxList ID="cblFlow" runat="server" RepeatLayout="Flow" RepeatDirection="Horizontal"><asp:ListItem>Red</asp:ListItem><asp:ListItem>Green</asp:ListItem></asp:CheckBoxList>
    </div>
    <div class="card">
        <h2><i class="fa-solid fa-circle-dot"></i> RadioButton and RadioButtonList</h2>
        <p><asp:RadioButton ID="radCard" runat="server" GroupName="Pay" Text="Card" Checked="true" OnCheckedChanged="Any_CheckedChanged" />
           <asp:RadioButton ID="radCash" runat="server" GroupName="Pay" Text="Cash" OnCheckedChanged="Any_CheckedChanged" /></p>
        <asp:RadioButtonList ID="rblSize" runat="server" OnSelectedIndexChanged="Any_SelectedIndexChanged">
            <asp:ListItem Value="S">Small</asp:ListItem><asp:ListItem Value="M" Selected="True">Medium</asp:ListItem><asp:ListItem Value="L">Large</asp:ListItem>
        </asp:RadioButtonList>
        <asp:RadioButtonList ID="rblList" runat="server" RepeatLayout="UnorderedList"><asp:ListItem>One</asp:ListItem><asp:ListItem>Two</asp:ListItem></asp:RadioButtonList>
    </div>
    <div class="card">
        <h2><i class="fa-solid fa-list-ul"></i> BulletedList</h2>
        <asp:BulletedList ID="blPlain" runat="server" BulletStyle="Square"><asp:ListItem>Plain text</asp:ListItem><asp:ListItem>A &amp; B</asp:ListItem></asp:BulletedList>
        <asp:BulletedList ID="blLinks" runat="server" DisplayMode="HyperLink" BulletStyle="Disc"><asp:ListItem Value="~/Default.aspx">Dashboard</asp:ListItem></asp:BulletedList>
        <asp:BulletedList ID="blActions" runat="server" DisplayMode="LinkButton" BulletStyle="LowerAlpha" FirstBulletNumber="3" OnClick="blActions_Click"><asp:ListItem>First action</asp:ListItem><asp:ListItem>Second action</asp:ListItem></asp:BulletedList>
    </div>
</div>
<div class="card">
    <asp:Button ID="btnRead" runat="server" Text="Read selections" OnClick="btnRead_Click" />
    <asp:Button ID="btnChange" runat="server" Text="Change in code" OnClick="btnChange_Click" CssClass="btn-plain" />
    <asp:Label ID="lblSummary" runat="server" CssClass="result" Text="Nothing read yet." />
</div>
</asp:Content>
