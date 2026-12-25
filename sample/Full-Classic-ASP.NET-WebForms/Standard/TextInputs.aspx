<%@ Page Title="Text and labels" Language="C#" MasterPageFile="~/Site.Master" AutoEventWireup="true" CodeBehind="TextInputs.aspx.cs" Inherits="ClassASPNET.TextInputsPage" %>
<asp:Content ID="Body" ContentPlaceHolderID="MainContent" runat="server">
<div class="cols">
    <div class="card">
        <h2><i class="fa-solid fa-keyboard"></i> TextBox</h2>
        <div class="field"><asp:Label ID="lblName" runat="server" AssociatedControlID="txtName" Text="Name" /><asp:TextBox ID="txtName" runat="server" MaxLength="40" Columns="30" OnTextChanged="Any_TextChanged" placeholder="Full name" /></div>
        <div class="field"><asp:Label ID="lblPassword" runat="server" AssociatedControlID="txtPassword" Text="Password" /><asp:TextBox ID="txtPassword" runat="server" TextMode="Password" autocomplete="off" /></div>
        <div class="field"><asp:Label ID="lblNotes" runat="server" AssociatedControlID="txtNotes" Text="Notes" /><asp:TextBox ID="txtNotes" runat="server" TextMode="MultiLine" Rows="4" Columns="34" OnTextChanged="Any_TextChanged" /></div>
        <div class="field"><asp:Label ID="lblEmail" runat="server" AssociatedControlID="txtEmail" Text="Email" /><asp:TextBox ID="txtEmail" runat="server" TextMode="Email" /></div>
        <div class="field"><asp:Label ID="lblAge" runat="server" AssociatedControlID="txtAge" Text="Age" /><asp:TextBox ID="txtAge" runat="server" TextMode="Number" Width="6em" /></div>
        <div class="field"><asp:Label ID="lblStart" runat="server" AssociatedControlID="txtStart" Text="Start date" /><asp:TextBox ID="txtStart" runat="server" TextMode="Date" /></div>
        <div class="field"><asp:Label ID="lblFixed" runat="server" AssociatedControlID="txtFixed" Text="Read only" /><asp:TextBox ID="txtFixed" runat="server" ReadOnly="true" Text="Cannot be edited" /></div>
        <div class="field"><asp:Label ID="lblAuto" runat="server" AssociatedControlID="txtAuto" Text="Posts back on change" /><asp:TextBox ID="txtAuto" runat="server" AutoPostBack="true" OnTextChanged="Any_TextChanged" /></div>
        <asp:Button ID="btnSubmit" runat="server" Text="Submit" OnClick="btnSubmit_Click" />
    </div>
    <div>
        <div class="card">
            <h2><i class="fa-solid fa-tag"></i> Label, Literal and Localize</h2>
            <p><asp:Label ID="lblStyled" runat="server" Text="Styled label" BackColor="#E2F0EF" BorderColor="Teal" BorderStyle="Solid" BorderWidth="1px" Font-Italic="true" Font-Size="Large" Font-Names="Georgia,serif" /></p>
            <p><asp:Literal ID="litPass" runat="server" Mode="PassThrough" Text="<em>PassThrough markup</em>" /></p>
            <p><asp:Literal ID="litEncode" runat="server" Mode="Encode" Text="<em>Encoded markup</em>" /></p>
            <p><asp:Localize ID="locText" runat="server" Text="Localize text" /></p>
        </div>
        <div class="card">
            <h2><i class="fa-solid fa-eye-slash"></i> HiddenField</h2>
            <asp:HiddenField ID="hidToken" runat="server" Value="original" OnValueChanged="hidToken_ValueChanged" />
            <p>Current value: <asp:Label ID="lblToken" runat="server" /></p>
        </div>
        <div class="card">
            <h2>Result</h2>
            <asp:Literal ID="litResult" runat="server" Mode="Encode" Text="Not submitted." />
        </div>
    </div>
</div>
</asp:Content>
